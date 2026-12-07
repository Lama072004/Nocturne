//! Direkte Verbindung Kotlin -> Rust (JNI), am Flutter-Teil vorbei.
//!
//! WARUM ein zweiter Weg neben flutter_rust_bridge?
//! Der Android-Dienst muss den Rust-Kern auch dann erreichen, wenn die
//! Flutter-Oberfläche gar nicht läuft (Bildschirm aus, App aus den letzten
//! Apps gewischt, Start über Android Auto):
//!  - der Audio-Thread von ExoPlayer für die Klangeffekte (`NativeDsp`),
//!  - der Wiedergabe-Dienst für Stream- und Cover-Adressen (`NativeCore`).
//!
//! Beide Wege landen in derselben geladenen Bibliothek und damit bei
//! denselben globalen Daten: Was die Oberfläche einstellt, gilt sofort auch
//! für den Dienst.
//!
//! Die Funktionsnamen folgen dem JNI-Schema `Java_<Paket>_<Klasse>_<Methode>`
//! und gehören zu den Kotlin-Klassen `NativeDsp` und `NativeCore` im Paket
//! `io.github.lama072004.nocturne`. Wer das Paket umbenennt, muss die Namen
//! hier anpassen.
//!
//! # Panics
//! Ein Rust-Panic, der über die JNI-Grenze hinausläuft, beendet den ganzen
//! App-Prozess. Deshalb fängt [`guard`] jeden Panic ab und liefert einen
//! harmlosen Ersatzwert: Im schlimmsten Fall läuft ein Audio-Block ohne
//! Effekte durch, statt dass die App abstürzt.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{LazyLock, Mutex};

use jni::objects::{JByteArray, JByteBuffer, JClass, JString};
use jni::sys::{jboolean, jbyteArray, jfloat, jint, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;

use crate::api::models::ReplayGainInfo;
use crate::dsp::chain::{self, DspChain};

/// Die eine Effektkette des Players. Der Mutex ist praktisch nie umkämpft:
/// Nur der Audio-Thread benutzt sie.
static CHAIN: LazyLock<Mutex<DspChain>> = LazyLock::new(|| Mutex::new(DspChain::default()));

/// Führt `f` aus und fängt einen Panic ab (siehe Modul-Kommentar).
fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// Gibt einen Rust-String als Java-String zurück; `None` wird zu `null`.
fn java_string(env: &mut JNIEnv, s: Option<String>) -> jstring {
    s.and_then(|s| env.new_string(s).ok())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// ---------------------------------------------------------------------------
// NativeCore: Einrichtung und Adressen für den Wiedergabe-Dienst
// ---------------------------------------------------------------------------

/// Richtet den Kern ein, falls Flutter das noch nicht getan hat.
/// `storage_key` ist der Schlüssel aus dem Android-Keystore, mit dem die
/// Anmeldung verschlüsselt gespeichert wird.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    storage_key: JByteArray,
) {
    guard((), || {
        let dir = string(&mut env, &data_dir);
        let key = env.convert_byte_array(&storage_key).unwrap_or_default();
        // Fehler hier dürfen den Dienst nicht abstürzen lassen: Dann läuft
        // er eben ohne gespeicherte Anmeldung.
        let _ = crate::api::app::ensure_core(dir, key);
    })
}

/// Abspiel-Adresse eines Titels in der gerade passenden Qualität.
///
/// Der Dienst löst die Adresse selbst auf, statt sie von der Oberfläche im
/// MediaItem zu bekommen: Sie enthält die Anmeldedaten und soll deshalb
/// nicht über die Mediensitzung für andere Apps lesbar sein.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeStreamUrl(
    mut env: JNIEnv,
    _class: JClass,
    song_id: JString,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let id = string(&mut env, &song_id);
        let url = crate::api::library::stream_url(&id);
        java_string(&mut env, url)
    })
}

/// Adresse eines Covers in der gewünschten Kantenlänge.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeCoverUrl(
    mut env: JNIEnv,
    _class: JClass,
    cover_id: JString,
    size: jint,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let id = string(&mut env, &cover_id);
        let url = crate::api::library::cover_url(id, size.clamp(32, 2048) as u32);
        java_string(&mut env, url)
    })
}

/// Kinder eines Knotens im Inhaltsbaum als JSON-Liste (Android Auto,
/// Assistent, Widgets). Bei einem Fehler eine leere Liste – der Dienst
/// zeigt dann einfach nichts an, statt abzustürzen.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeBrowse(
    mut env: JNIEnv,
    _class: JClass,
    parent_id: JString,
    german: jboolean,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let parent = string(&mut env, &parent_id);
        let items = crate::core::browse::children(&parent, german != JNI_FALSE).unwrap_or_default();
        let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_owned());
        java_string(&mut env, Some(json))
    })
}

/// Sprachsuche: abspielbare Titel als JSON-Liste.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeSearch(
    mut env: JNIEnv,
    _class: JClass,
    query: JString,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let query = string(&mut env, &query);
        let items = crate::core::browse::search(&query).unwrap_or_default();
        let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_owned());
        java_string(&mut env, Some(json))
    })
}

/// Spielt einen Eintrag aus dem Inhaltsbaum: setzt die Warteschlange und
/// liefert sie als JSON (`null`, wenn der Eintrag nicht abspielbar ist).
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativePlayFromMediaId(
    mut env: JNIEnv,
    _class: JClass,
    media_id: JString,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let id = string(&mut env, &media_id);
        let json = crate::api::queue::play_from_media_id(&id);
        java_string(&mut env, json)
    })
}

/// Zuletzt gespeicherte Warteschlange samt Position ("Weiterspielen").
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeResume(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let json = crate::api::queue::resume_json();
        java_string(&mut env, json)
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeSavePosition(
    _env: JNIEnv,
    _class: JClass,
    position_ms: jlong,
) {
    guard((), || crate::api::queue::save_position(position_ms))
}

/// Netzart vom Dienst: 0 = kein Netz, 1 = WLAN/ungemessen, 2 = mobil.
/// Davon hängt ab, in welcher Qualität neue Titel angefordert werden –
/// auch wenn die Flutter-Oberfläche nicht läuft.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeSetNetwork(
    _env: JNIEnv,
    _class: JClass,
    kind: jint,
) {
    use crate::api::library::NetworkKind;
    guard((), || {
        crate::api::library::set_network_kind(match kind {
            0 => NetworkKind::None,
            2 => NetworkKind::Mobile,
            _ => NetworkKind::Wifi,
        })
    })
}

/// Ein Titel wurde gehört: in den Verlauf schreiben und dem Server melden.
/// Der Dienst zählt die Hörzeit selbst, weil die Flutter-Oberfläche
/// beendet sein kann, während die Musik weiterläuft.
///
/// `duration_ms`: Länge laut Player (0 = unbekannt) – Ersatz, wenn der
/// Server keine Länge liefert. `ended_at_ms`: Wanduhr am Titelende, damit
/// der Verlauf nicht den (späteren) Zeitpunkt der Verarbeitung bekommt.
/// Die Millisekunden gehen ungekürzt nach Rust; gekürzt wird erst nach der
/// Halbe-Länge-Prüfung (siehe `db::counts_as_scrobble_ms`).
///
/// VERTRAG: Signatur muss zu `NativeCore.nativeReportPlay` passen
/// (String, long, long, long).
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeReportPlay(
    mut env: JNIEnv,
    _class: JClass,
    entry_id: JString,
    listened_ms: jlong,
    duration_ms: jlong,
    ended_at_ms: jlong,
) {
    guard((), || {
        let id = string(&mut env, &entry_id);
        if let Some(track) = crate::api::queue::track_for_entry(&id) {
            let _ = crate::api::stats::report_play(track, listened_ms, duration_ms, ended_at_ms);
        }
    })
}

/// "Läuft gerade" an den Server melden.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeNowPlaying(
    mut env: JNIEnv,
    _class: JClass,
    entry_id: JString,
) {
    guard((), || {
        let id = string(&mut env, &entry_id);
        if let Some(track) = crate::api::queue::note_playing(&id) {
            crate::api::stats::report_now_playing(track.id);
        }
    })
}

/// Titelwechsel ohne laufende Oberfläche: Rust führt die Warteschlange nach.
/// Liefert die neue Liste als JSON, falls ExoPlayer sie braucht, sonst null.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeTransition(
    mut env: JNIEnv,
    _class: JClass,
    entry_id: JString,
    wrapped: jboolean,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let id = string(&mut env, &entry_id);
        let json = crate::api::queue::service_transition(&id, wrapped != 0);
        java_string(&mut env, json)
    })
}

/// Autoplay: Eintrag `entry_id` hat zu spielen begonnen. Ist er der letzte
/// der Warteschlange (und Autoplay an, „Wiederholen“ aus), stellt Rust neue
/// Titel zusammen und liefert sie als JSON (`{"index":0,"positionMs":0,
/// "items":[…]}`) zum Anhängen; sonst null.
///
/// BLOCKIERT (Netzanfrage nach ähnlichen Titeln): Nur vom Netz-Thread des
/// Dienstes aufrufen, nie vom Haupt-Thread.
///
/// VERTRAG: passt zu `NativeCore.nativeAutoplay(String): String?`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeAutoplay(
    mut env: JNIEnv,
    _class: JClass,
    entry_id: JString,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let id = string(&mut env, &entry_id);
        let json = crate::api::radio::autoplay_for_entry(&id);
        java_string(&mut env, json)
    })
}

/// „Auf anderem Gerät weiterhören“: Stand am Server speichern (bei Pause,
/// Titelwechsel, Verlassen). Leere `entry_id` = unbekannt. BLOCKIERT
/// (Netz) – nur vom Netz-Thread des Dienstes.
///
/// VERTRAG: passt zu `NativeCore.nativeSyncSave(String, long)`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeSyncSave(
    mut env: JNIEnv,
    _class: JClass,
    entry_id: JString,
    position_ms: jlong,
) {
    guard((), || {
        let id = string(&mut env, &entry_id);
        let id = (!id.is_empty()).then_some(id);
        crate::api::play_sync::save_from_service(id.as_deref(), position_ms);
    })
}

/// Gerätename (Hersteller + Modell) für den Client-Namen beim Speichern.
///
/// VERTRAG: passt zu `NativeCore.nativeSetDeviceName(String)`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeSetDeviceName(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
) {
    guard((), || {
        let name = string(&mut env, &name);
        crate::api::play_sync::play_sync_set_device(name);
    })
}

// ---------------------------------------------------------------------------
// Radiosender (Live-Streams)
// ---------------------------------------------------------------------------

/// Abspiel-Adresse eines Senders als JSON `{"url":"…","hls":false}`; null,
/// wenn der Sender unbekannt ist oder seine Wiedergabeliste nicht lesbar ist.
/// Wiedergabelisten (`.m3u`/`.pls`) werden dabei aufgelöst.
///
/// BLOCKIERT (Netz) – nur vom Netz-Thread des Dienstes.
///
/// VERTRAG: passt zu `NativeCore.nativeStationStream(String): String?`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeStationStream(
    mut env: JNIEnv,
    _class: JClass,
    station_id: JString,
) -> jstring {
    guard(std::ptr::null_mut(), || {
        let id = string(&mut env, &station_id);
        let json = crate::api::stations::station_stream_json(&id);
        java_string(&mut env, json)
    })
}

/// Ein Abschnitt gehörtes Radio (nur Zeit mit wirklich laufendem Ton).
/// Schnell (ein Datenbank-Eintrag), darf auf dem Haupt-Thread laufen.
///
/// VERTRAG: passt zu `NativeCore.nativeRadioListen(String, String, long, long)`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeRadioListen(
    mut env: JNIEnv,
    _class: JClass,
    station_id: JString,
    station_name: JString,
    secs: jlong,
    ended_at_ms: jlong,
) {
    guard((), || {
        let id = string(&mut env, &station_id);
        let name = string(&mut env, &station_name);
        crate::api::stations::record_listen(&id, &name, secs, ended_at_ms);
    })
}

// ---------------------------------------------------------------------------
// Backup (Roadmap Punkt 7)
// ---------------------------------------------------------------------------
//
// WARUM über JNI und nicht über Flutter? Das automatische Backup läuft als
// JobScheduler-Auftrag, auch wenn die App geschlossen ist. Dann gibt es keine
// Flutter-Oberfläche, wohl aber diese Bibliothek (wie beim Wiedergabe-Dienst).
// Den Ordner (Storage Access Framework) kennt nur Android, den Inhalt nur der
// Kern – deshalb reichen wir nur Bytes hin und her.

/// Erzeugt die Backup-Datei. Leeres Feld = seit dem letzten erfolgreichen
/// Backup nichts geändert (nur ohne `force`); null = Fehler.
/// Kann bei langem Hörverlauf etwas dauern – nicht auf dem Haupt-Thread.
///
/// VERTRAG: passt zu `NativeCore.nativeBackupExport(Boolean): ByteArray?`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeBackupExport(
    env: JNIEnv,
    _class: JClass,
    force: jboolean,
) -> jbyteArray {
    guard(std::ptr::null_mut(), || {
        let bytes = match crate::core::backup::export_current(force != JNI_FALSE) {
            Ok(crate::core::backup::Export::Data(b)) => b,
            Ok(crate::core::backup::Export::Unchanged) => Vec::new(),
            Err(_) => return std::ptr::null_mut(),
        };
        env.byte_array_from_slice(&bytes).map(|a| a.into_raw()).unwrap_or(std::ptr::null_mut())
    })
}

/// Android meldet: Die zuletzt erzeugte Datei liegt vollständig im Ordner.
/// Erst dann gilt ihr Inhalt als gesichert („nur bei Änderungen“).
///
/// VERTRAG: passt zu `NativeCore.nativeBackupCommit()`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeBackupCommit(
    _env: JNIEnv,
    _class: JClass,
) {
    guard((), || {
        let _ = crate::core::backup::mark_saved();
    })
}

/// Spielt ein Backup ein. null = geklappt, sonst ein Fehlercode
/// (`not_backup`, `too_new`, `corrupt:…`, `failed:…`). Bei einem Fehler ist
/// nichts verändert.
///
/// VERTRAG: passt zu `NativeCore.nativeBackupRestore(ByteArray): String?`.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeCore_nativeBackupRestore(
    mut env: JNIEnv,
    _class: JClass,
    data: JByteArray,
) -> jstring {
    // Ersatzwert bei einem Panic darf NICHT null sein (null heißt „geklappt“).
    let panicked = java_string(&mut env, Some("failed:panic".to_owned()));
    guard(panicked, || {
        let result = match env.convert_byte_array(&data) {
            Ok(bytes) => crate::core::backup::restore_bytes(&bytes).err().map(|e| e.code()),
            Err(_) => Some("failed:read".to_owned()),
        };
        java_string(&mut env, result)
    })
}

// ---------------------------------------------------------------------------
// NativeDsp: Klangeffekte im Audio-Thread
// ---------------------------------------------------------------------------

/// Verarbeitet `length` Bytes 16-Bit-PCM im direkten Puffer an Ort und Stelle.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeDsp_nativeProcess(
    env: JNIEnv,
    _class: JClass,
    buffer: JByteBuffer,
    offset: jint,
    length: jint,
    sample_rate: jint,
    channels: jint,
) {
    guard((), || {
        let (Ok(ptr), Ok(capacity)) =
            (env.get_direct_buffer_address(&buffer), env.get_direct_buffer_capacity(&buffer))
        else {
            return;
        };
        let (offset, length) = (offset.max(0) as usize, length.max(0) as usize);
        // Grenzen prüfen, bevor wir auf rohen Speicher zugreifen. `checked_add`
        // schützt zusätzlich vor einem Überlauf der Summe.
        let Some(end) = offset.checked_add(length) else { return };
        if ptr.is_null() || end > capacity {
            return;
        }
        // SAFETY: `ptr` zeigt auf einen direkten ByteBuffer mit mindestens
        // `capacity` Bytes; der Bereich [offset, offset+length) wurde gerade
        // geprüft. Kotlin fasst den Puffer während dieses Aufrufs nicht an.
        let data = unsafe { std::slice::from_raw_parts_mut(ptr.add(offset), length) };
        // Ein vergiftetes Schloss (früherer Panic) übernehmen wir einfach:
        // Der Zustand der Kette ist nur Filter-Verlauf, der sich selbst heilt.
        let mut chain = CHAIN.lock().unwrap_or_else(|e| e.into_inner());
        chain.process_i16_bytes(data, sample_rate.max(1) as u32, channels.max(0) as usize);
    })
}

/// Filterverläufe löschen (nach dem Spulen oder Titel-Sprung).
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeDsp_nativeReset(
    _env: JNIEnv,
    _class: JClass,
) {
    guard((), || {
        CHAIN.lock().unwrap_or_else(|e| e.into_inner()).reset();
    })
}

#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeDsp_nativeIsActive(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    guard(JNI_FALSE, || if chain::is_active() { JNI_TRUE } else { JNI_FALSE })
}

/// ReplayGain-Werte des Titels, der jetzt beginnt. NaN = Wert fehlt.
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeDsp_nativeSetTrackGain(
    _env: JNIEnv,
    _class: JClass,
    track_gain: jfloat,
    album_gain: jfloat,
    track_peak: jfloat,
    album_peak: jfloat,
) {
    guard((), || {
        let opt = |v: f32| (!v.is_nan()).then_some(v);
        chain::set_track_gain(Some(&ReplayGainInfo {
            track_gain_db: opt(track_gain),
            album_gain_db: opt(album_gain),
            track_peak: opt(track_peak),
            album_peak: opt(album_peak),
        }));
    })
}

/// Android meldet das aktuelle Ausgabegerät (für EQ-Profile je Gerät).
#[no_mangle]
pub extern "system" fn Java_io_github_lama072004_nocturne_NativeDsp_nativeSetOutputDevice(
    mut env: JNIEnv,
    _class: JClass,
    key: JString,
    name: JString,
) {
    guard((), || {
        let (key, name) = (string(&mut env, &key), string(&mut env, &name));
        crate::api::dsp::set_output_device(key, name);
    })
}
