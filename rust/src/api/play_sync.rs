//! „Auf anderem Gerät weiterhören“: Warteschlange am Server speichern und
//! beim Öffnen anbieten, den Stand eines anderen Geräts zu übernehmen.
//!
//! Die Regeln (wann fragen, was senden) stehen in `core::play_sync`. Hier:
//! Gerätename/Client-Kennung, Merker in der `meta`-Tabelle (KEINE neue
//! Tabelle, das Schema bleibt v4) und die Aufrufe zum Server.
//!
//! # Wann wird gespeichert?
//! Nur bei Ereignissen, die der Android-Dienst ohnehin meldet: Pause,
//! Titelwechsel, Verlassen der App (`save_from_service`, über JNI). Es gibt
//! bewusst KEINEN Zeitgeber – ein Speichern alle paar Sekunden hielte Funk
//! und Prozessor wach und kostete Akku. Der Preis: Wer am anderen Gerät
//! übernimmt, während hier noch läuft, landet am Anfang des laufenden
//! Titels (bzw. dort, wo zuletzt pausiert wurde).
//!
//! # Was können die Server?
//! Nur die Subsonic-API hat `savePlayQueue`/`getPlayQueue`. Jellyfin/Emby
//! kennen je Titel eine Fortsetzungsposition, aber keine gespeicherte
//! Warteschlange; Plex ebenfalls nicht. Dort ist die Funktion aus und die
//! Einstellungen sagen „von diesem Server nicht unterstützt“.

use std::sync::{Mutex, RwLock};

use crate::api::library;
use crate::api::models::Track;
use crate::api::queue::QueueSnapshot;
use crate::api::settings;
use crate::core::play_sync::{self, LocalView, SavePayload};
use crate::core::{db, runtime};
use crate::server::RemotePlayQueue;

const KEY_CLIENT_ID: &str = "play_sync.client_id";
const KEY_LOCAL_MS: &str = "play_sync.local_ms";
const KEY_DISMISSED: &str = "play_sync.dismissed_ms";

/// Gerätename („Pixel 7“), gemeldet von Dienst und Oberfläche.
static DEVICE: RwLock<Option<String>> = RwLock::new(None);
/// Der zuletzt angebotene Server-Stand (für „übernehmen“/„ablehnen“).
static OFFER: Mutex<Option<RemotePlayQueue>> = Mutex::new(None);
/// Zuletzt gesendetes Abbild: Gleiches wird nicht noch einmal gesendet
/// (Pause direkt nach einem Titelwechsel ergäbe sonst zwei gleiche Anfragen).
static LAST_SENT: Mutex<Option<SavePayload>> = Mutex::new(None);

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn meta_i64(key: &str) -> Option<i64> {
    db::get_meta(key).ok().flatten().and_then(|v| v.parse().ok())
}

/// Zufällige Kurzkennung dieses Geräts, einmal erzeugt und gemerkt.
fn client_id() -> String {
    if let Some(id) = db::get_meta(KEY_CLIENT_ID).ok().flatten().filter(|s| !s.is_empty()) {
        return id;
    }
    use rand::Rng;
    let id = format!("{:04x}", rand::thread_rng().gen::<u16>());
    let _ = db::set_meta(KEY_CLIENT_ID, &id);
    id
}

/// Der Client-Name, den dieses Gerät beim Speichern mitschickt.
fn own_client() -> String {
    let device = DEVICE.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    play_sync::client_name(&device, &client_id())
}

/// Ist der Abgleich gerade möglich und gewünscht? (Einstellung an, Server
/// kann es, angemeldet, online.)
fn active() -> Option<std::sync::Arc<crate::server::ServerClient>> {
    if !settings::current().play_queue_sync || library::is_offline() {
        return None;
    }
    let c = library::client().ok()?;
    c.capabilities().play_queue_sync.then_some(c)
}

/// Gerätename setzen (Hersteller + Modell, von Android). `sync`, weil er
/// nur in den Speicher geht.
#[flutter_rust_bridge::frb(sync)]
pub fn play_sync_set_device(name: String) {
    let name = name.trim();
    if !name.is_empty() {
        *DEVICE.write().unwrap_or_else(|e| e.into_inner()) = Some(name.to_owned());
    }
}

/// Das Angebot an die Oberfläche: von welchem Gerät, welcher Titel, wo.
#[derive(Debug, Clone)]
pub struct RemoteQueueOffer {
    /// Anzeigename des anderen Geräts; leer = unbekannt.
    pub device: String,
    /// Der dort laufende Titel (falls der Server ihn kennt).
    pub track: Option<Track>,
    pub position_ms: i64,
    /// Wann dort zuletzt gespeichert wurde (Unix-ms).
    pub changed_ms: i64,
    pub track_count: u32,
}

/// Fragt den Server, ob ein anderes Gerät einen neueren Stand hat.
///
/// `None` in allen „nichts zu tun“-Fällen: Funktion aus, Server kann es
/// nicht, offline, kein oder eigener oder älterer Stand. Netzfehler
/// ebenfalls `None` – beim Öffnen der App soll deswegen keine Fehlermeldung
/// erscheinen.
pub fn play_sync_check() -> Option<RemoteQueueOffer> {
    let c = active()?;
    let remote = runtime::block_on_net(c.get_play_queue()).ok().flatten()?;
    let own = own_client();
    let (song, position) = crate::api::queue::local_song_and_position();
    let view = LocalView {
        own_client: &own,
        last_local_ms: meta_i64(KEY_LOCAL_MS),
        dismissed_changed_ms: meta_i64(KEY_DISMISSED),
        current_song: song.as_deref(),
        position_ms: position,
    };
    if !play_sync::should_offer(&remote, &view) {
        return None;
    }
    let idx = play_sync::adopt_index(&remote);
    let offer = RemoteQueueOffer {
        device: play_sync::display_device(remote.changed_by.as_deref()),
        track: remote.tracks.get(idx).cloned(),
        position_ms: remote.position_ms.max(0),
        changed_ms: remote.changed_ms.unwrap_or(0),
        track_count: remote.tracks.len() as u32,
    };
    *OFFER.lock().unwrap_or_else(|e| e.into_inner()) = Some(remote);
    Some(offer)
}

/// Ergebnis von „übernehmen“: neue Warteschlange plus Startposition.
#[derive(Debug, Clone)]
pub struct PlaySyncAdoption {
    pub snapshot: QueueSnapshot,
    pub position_ms: i64,
}

/// „Ja, weiterhören“: übernimmt den angebotenen Stand KOMPLETT (siehe
/// `api::queue::adopt`). `None`, wenn es nichts (mehr) zu übernehmen gibt.
#[flutter_rust_bridge::frb(sync)]
pub fn play_sync_accept() -> Option<PlaySyncAdoption> {
    let remote = OFFER.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    if remote.tracks.is_empty() {
        return None;
    }
    // Merken, damit dieser Stand nicht gleich noch einmal angeboten wird
    // (bis dieses Gerät selbst speichert, steht er ja noch am Server).
    if let Some(changed) = remote.changed_ms {
        let _ = db::set_meta(KEY_DISMISSED, &changed.to_string());
    }
    let _ = db::set_meta(KEY_LOCAL_MS, &now_ms().to_string());
    let index = play_sync::adopt_index(&remote);
    let device = play_sync::display_device(remote.changed_by.as_deref());
    let name = (!device.is_empty()).then_some(device);
    let position = remote.position_ms.max(0);
    Some(PlaySyncAdoption { snapshot: crate::api::queue::adopt(remote.tracks, index, name, position), position_ms: position })
}

/// Wartet ein Angebot noch auf „Ja“/„Nein“? (Siehe [`save_from_service`].)
fn offer_open() -> bool {
    OFFER.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// „Nein“: Dieser Stand wird nicht wieder angeboten (ein neuerer schon).
#[flutter_rust_bridge::frb(sync)]
pub fn play_sync_dismiss() {
    if let Some(remote) = OFFER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        if let Some(changed) = remote.changed_ms {
            let _ = db::set_meta(KEY_DISMISSED, &changed.to_string());
        }
    }
}

/// Speichert den Stand am Server. Aufgerufen vom Android-Dienst bei Pause,
/// Titelwechsel und Verlassen – auf dessen Netz-Thread, nie auf dem
/// Haupt-Thread (die Anfrage kann dauern).
///
/// Merkt sich die Zeit der letzten Aktivität hier (auch offline): Wer
/// offline weitergehört hat, soll danach nicht gefragt werden, ob er den
/// älteren Stand eines anderen Geräts übernehmen will.
///
/// "Aktivität" heißt: Der Dienst ruft das nur auf, wenn in seiner Sitzung
/// wirklich Musik lief (Kotlin `PlaySyncGate`). Zusätzlich hier:
/// Solange ein Weiterhör-Angebot offen ist (der Nutzer hat noch nicht
/// geantwortet), wird WEDER gespeichert NOCH `local_ms` hochgesetzt. WARUM?
/// Sonst überschriebe dieses Gerät den angebotenen, neueren Stand am Server,
/// bevor der Nutzer „Weiterhören“ tippen kann – und `local_ms` ließe den
/// Stand beim nächsten Öffnen nicht mehr anbieten.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn save_from_service(entry_id: Option<&str>, position_ms: i64) {
    if offer_open() {
        return;
    }
    let _ = db::set_meta(KEY_LOCAL_MS, &now_ms().to_string());
    let Some(c) = active() else { return };
    let Some(payload) = crate::api::queue::sync_payload(entry_id, position_ms) else { return };
    {
        let last = LAST_SENT.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&payload) {
            return;
        }
    }
    let client = own_client();
    let sent = runtime::block_on_net(c.save_play_queue(
        &payload.song_ids,
        payload.current.as_deref(),
        payload.position_ms,
        &client,
    ));
    // Nur bei Erfolg merken: Ein gescheitertes Senden soll beim nächsten
    // Ereignis wiederholt werden.
    if sent.is_ok() {
        *LAST_SENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_id_is_created_once_and_kept() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        let a = client_id();
        assert_eq!(a.len(), 4);
        assert_eq!(client_id(), a, "gleiche Kennung bei jedem Aufruf");
        play_sync_set_device("  ".into());
        play_sync_set_device("Google Pixel 7".into());
        assert_eq!(own_client(), format!("Nocturne (Google Pixel 7 #{a})"));
    }

    #[test]
    fn dismiss_and_accept_without_offer_do_nothing() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        *OFFER.lock().unwrap() = None;
        play_sync_dismiss();
        assert!(play_sync_accept().is_none());
        assert_eq!(meta_i64(KEY_DISMISSED), None);
    }

    #[test]
    fn dismiss_remembers_the_offered_state() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        *OFFER.lock().unwrap() = Some(RemotePlayQueue {
            tracks: vec![Track { id: "a".into(), ..Default::default() }],
            changed_ms: Some(1234),
            ..Default::default()
        });
        play_sync_dismiss();
        assert_eq!(meta_i64(KEY_DISMISSED), Some(1234));
        assert!(OFFER.lock().unwrap().is_none());
    }

    /// Regressionstest: Solange ein Angebot offen ist, darf der Dienst weder
    /// speichern noch „hier wurde gehört“ vermerken.
    #[test]
    fn no_save_and_no_activity_mark_while_offer_is_open() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        *OFFER.lock().unwrap() = Some(RemotePlayQueue {
            tracks: vec![Track { id: "a".into(), ..Default::default() }],
            changed_ms: Some(1234),
            ..Default::default()
        });
        save_from_service(Some("e1"), 5_000);
        assert_eq!(meta_i64(KEY_LOCAL_MS), None, "offenes Angebot: kein Aktivitäts-Merker");
        assert!(offer_open(), "Angebot bleibt bestehen");

        // Nach „Nein“ zählt echte Aktivität wieder (Senden selbst scheitert
        // hier mangels Server still – es geht nur um den Merker).
        play_sync_dismiss();
        save_from_service(Some("e1"), 5_000);
        assert!(meta_i64(KEY_LOCAL_MS).is_some());
    }
}
