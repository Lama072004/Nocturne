//! Sichern und Wiederherstellen (Roadmap Punkt 7): WAS in der Backup-Datei
//! steht und wie sie wieder eingespielt wird.
//!
//! Arbeitsteilung:
//!  - **Rust (hier)** erzeugt den Inhalt und spielt ihn wieder ein. Nur der
//!    Kern kennt Datenbank, Einstellungen und EQ-Profile.
//!  - **Android** (`BackupManager.kt`) schreibt/liest die Datei im vom Nutzer
//!    gewählten Ordner (Storage Access Framework), behält die letzten fünf
//!    Stände und plant das automatische Backup (JobScheduler). Es ruft diese
//!    Funktionen über JNI auf (`jni_bridge.rs`) – deshalb klappt das
//!    automatische Backup auch ohne geöffnete App, genau wie der
//!    Wiedergabe-Dienst.
//!
//! # Inhalt
//! Hörverlauf, Radio-Hörzeiten, gespeicherte Jahresrückblicke (ohne die aus
//! Testdaten des Debug-Werkzeugs gerechneten), Einstellungen
//! (Themes, Wischgesten …), Klang (EQ-Profile), Smart-Playlists, Pins,
//! Playlist-Ordner, vorgemerkte Playlists, vorgemerkte Änderungen und die
//! Merkzettel der Oberfläche.
//!
//! NICHT enthalten: Downloads, Cache, Songtexte, die Bibliothekskopie (alles
//! kommt wieder vom Server) und **keine Anmeldedaten** (Passwort, Token,
//! Server-Adresse liegen verschlüsselt in `session.enc` und werden hier nie
//! gelesen). Nach dem Wiederherstellen meldet man sich neu an. Merkzettel,
//! deren Schlüssel nach Zugangsdaten klingt, werden zusätzlich ausgefiltert
//! (falls ein künftiger Bildschirm so etwas einmal dort ablegt).
//!
//! # Format
//! Eine JSON-Datei, KEIN Zip: Es gibt keine Pfade oder Dateinamen in der
//! Datei, die beim Einspielen irgendwohin geschrieben würden – damit sind
//! Pfad- und Zip-Angriffe („../../“) ausgeschlossen. Geschrieben wird nur an
//! feste Stellen (Datenbank, `settings.json`, `dsp.json`).
//!
//! `version` zählt das Format. Ältere Fassungen bleiben lesbar: Jeder Teil
//! ist optional; fehlt ein Teil (älteres Backup kannte ihn noch nicht), bleibt
//! der heutige Stand dieses Teils unangetastet. Eine NEUERE Fassung lehnen
//! wir ab („App aktualisieren“), statt Teile still zu verlieren.
//!
//! # Sicher einspielen
//! Erst wird die ganze Datei gelesen und geprüft. Ist sie kaputt oder fremd,
//! ändert sich NICHTS. Dann werden die neuen Einstellungs-Dateien vorbereitet
//! (`.staged`), die Datenbank in EINER Transaktion ersetzt und erst danach
//! die vorbereiteten Dateien per Umbenennen gültig gemacht.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use anyhow::Result;
use md5::{Digest, Md5};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::api::dsp::DspConfig;
use crate::api::settings::AppSettings;
use crate::core::{db, storage};

/// Kennung am Dateianfang: So erkennt das Einspielen fremde Dateien.
pub const FORMAT: &str = "nocturne-backup";
/// Aktuelle Fassung des Formats. Bei Änderungen hochzählen und `parse`
/// ältere Fassungen weiter lesen lassen.
pub const VERSION: u32 = 1;
/// Größere Dateien werden gar nicht erst gelesen (Schutz vor einer
/// riesigen fremden Datei, die den Speicher füllt). Ein Verlauf von zehn
/// Jahren bleibt weit darunter.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

const PREF_PREFIX: &str = "pref:";
/// Fingerabdruck des zuletzt ERFOLGREICH gesicherten Inhalts (Tabelle `meta`).
const FINGERPRINT_KEY: &str = "backup:fingerprint";

// ---------------------------------------------------------------------------
// Dateiformat
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
pub struct BackupFile {
    /// Immer [`FORMAT`]. Steht bewusst als ERSTES Feld in der Datei (siehe `parse`).
    pub format: String,
    pub version: u32,
    /// Unix-Sekunden beim Schreiben.
    #[serde(default)]
    pub created_at: i64,
    /// Datenbank-Schema, aus dem gesichert wurde (nur zur Information).
    #[serde(default)]
    pub db_schema: i32,
    #[serde(default)]
    pub data: BackupData,
}

/// Der eigentliche Inhalt. Jeder Teil ist optional (siehe Modul-Kommentar).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupData {
    pub settings: Option<AppSettings>,
    pub dsp: Option<DspConfig>,
    /// Merkzettel der Oberfläche, Schlüssel OHNE `pref:`.
    pub prefs: Option<BTreeMap<String, String>>,
    /// Titel, auf die `plays` verweisen – jeder nur einmal (spart viel Platz:
    /// Ein Lieblingstitel steht sonst hunderte Male mit allen Angaben drin).
    pub tracks: Option<Vec<BTrack>>,
    pub plays: Option<Vec<BPlay>>,
    pub radio_listens: Option<Vec<BRadio>>,
    pub year_reviews: Option<Vec<BYearReview>>,
    pub smart_playlists: Option<Vec<BSmart>>,
    pub library_pins: Option<Vec<BPin>>,
    pub playlist_folders: Option<Vec<BFolder>>,
    pub playlist_folder_items: Option<Vec<BFolderItem>>,
    pub pinned_playlists: Option<Vec<BPinnedPlaylist>>,
    pub pending_edits: Option<Vec<BPendingEdit>>,
    /// Zeilen, die sich nicht in die Felder oben lesen ließen (z. B. Text in
    /// einer Zahlenspalte nach einem Fremd-Import), mit ihren Rohwerten.
    ///
    /// WARUM? Früher wurden solche Zeilen beim Sichern übersprungen. Beim
    /// Einspielen wird aber jede Tabelle ERST geleert – die Zeile war danach
    /// still verloren. Jetzt reist sie unverändert mit und wird wieder
    /// eingefügt. Fehlt das Feld (ältere Datei), gibt es einfach keine.
    /// Kein neues `version`: Das Feld ist rein zusätzlich.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_rows: Option<Vec<BRawRow>>,
}

/// Eine roh gesicherte Zeile: Tabelle plus Werte in der Spaltenfolge aus
/// [`RAW_TABLES`]. Tabelle und Spalten kommen beim Einspielen IMMER aus dieser
/// festen Liste, nie aus der Datei – so kann eine manipulierte Datei keine
/// fremde Tabelle oder Spalte ansprechen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BRawRow {
    pub table: String,
    pub values: Vec<RawValue>,
}

/// Ein SQLite-Wert, so wie er in der Datenbank steht.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RawValue {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    /// Auch Text, der kein gültiges UTF-8 ist (lässt sich als JSON-Text
    /// nicht darstellen): Die Bytes bleiben erhalten, nur der Typ wird Blob.
    Blob(Vec<u8>),
}

impl From<rusqlite::types::ValueRef<'_>> for RawValue {
    fn from(v: rusqlite::types::ValueRef<'_>) -> Self {
        use rusqlite::types::ValueRef as V;
        match v {
            V::Null => RawValue::Null,
            V::Integer(i) => RawValue::Int(i),
            V::Real(f) => RawValue::Real(f),
            V::Text(b) => match std::str::from_utf8(b) {
                Ok(s) => RawValue::Text(s.to_owned()),
                Err(_) => RawValue::Blob(b.to_vec()),
            },
            V::Blob(b) => RawValue::Blob(b.to_vec()),
        }
    }
}

impl RawValue {
    fn to_sql(&self) -> rusqlite::types::Value {
        use rusqlite::types::Value as V;
        match self {
            RawValue::Null => V::Null,
            RawValue::Int(i) => V::Integer(*i),
            RawValue::Real(f) => V::Real(*f),
            RawValue::Text(s) => V::Text(s.clone()),
            RawValue::Blob(b) => V::Blob(b.clone()),
        }
    }
}

/// Gesicherte Tabellen mit ihren Spalten in Einfüge-Reihenfolge. Dieselbe
/// Folge benutzen die SELECTs beim Sichern, damit Rohwerte passen.
const RAW_TABLES: &[(&str, &[&str])] = &[
    (
        "plays",
        &[
            "track_id", "title", "artist", "artist_id", "album", "album_id", "cover_art_id", "played_at",
            "listened_secs", "track_json", "counted", "genre", "year",
        ],
    ),
    ("radio_listens", &["station_id", "station_name", "secs", "listened_at"]),
    ("year_reviews", &["year", "json", "created_at"]),
    ("smart_playlists", &["id", "json", "created_at"]),
    ("library_pins", &["kind", "item_id", "name", "cover_art_id", "position", "created_at"]),
    ("playlist_folders", &["id", "name", "position", "created_at"]),
    ("playlist_folder_items", &["playlist_id", "folder_id", "position"]),
    ("pinned_playlists", &["id", "name"]),
    ("pending_edits", &["action", "kind", "item_id", "value", "created_at", "attempts"]),
    // Nur Merkzettel (`pref:…`), siehe `validate`.
    ("meta", &["key", "value"]),
];

fn raw_columns(table: &str) -> Option<&'static [&'static str]> {
    RAW_TABLES.iter().find(|(t, _)| *t == table).map(|(_, c)| *c)
}

/// Eine gelesene Zeile: passend getippt oder – wenn das nicht geht – roh.
enum Read<T> {
    Typed(T),
    Raw(Vec<RawValue>),
}

/// Versucht `f`; scheitert die Umwandlung, werden die Spalten
/// `first..first + n` roh gelesen. Fehler beim ROH-Lesen (gibt es praktisch
/// nicht) gehen an den Aufrufer: Das Backup scheitert dann laut, statt
/// still etwas wegzulassen.
fn typed_or_raw<T>(
    r: &rusqlite::Row<'_>,
    first: usize,
    n: usize,
    f: impl FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Read<T>> {
    match f(r) {
        Ok(t) => Ok(Read::Typed(t)),
        Err(_) => (first..first + n).map(|i| Ok(RawValue::from(r.get_ref(i)?))).collect::<rusqlite::Result<_>>().map(Read::Raw),
    }
}

/// Die Titel-Spalten einer Wiedergabe (genau wie in `plays`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BTrack {
    pub track_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_id: Option<String>,
    /// Gespeichertes Titel-JSON, unverändert übernommen.
    pub json: String,
}

/// Eine Wiedergabe. Kurze Feldnamen: Diese Zeile kommt zehntausendfach vor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BPlay {
    /// Index in `tracks`.
    #[serde(rename = "t")]
    pub track: u32,
    #[serde(rename = "at")]
    pub played_at: i64,
    #[serde(rename = "s")]
    pub secs: i64,
    #[serde(rename = "c")]
    pub counted: bool,
    #[serde(rename = "g", default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(rename = "y", default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BRadio {
    pub station_id: String,
    #[serde(default)]
    pub station_name: Option<String>,
    pub secs: i64,
    pub listened_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BYearReview {
    pub year: i32,
    pub json: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BSmart {
    pub id: String,
    pub json: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BPin {
    pub kind: String,
    pub item_id: String,
    pub name: String,
    #[serde(default)]
    pub cover_art_id: Option<String>,
    pub position: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BFolder {
    pub id: String,
    pub name: String,
    pub position: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BFolderItem {
    pub playlist_id: String,
    pub folder_id: String,
    pub position: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BPinnedPlaylist {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BPendingEdit {
    pub action: String,
    pub kind: String,
    pub item_id: String,
    pub value: i64,
    pub created_at: i64,
    #[serde(default)]
    pub attempts: i64,
}

/// Warum ein Wiederherstellen nicht ging. `code` geht an die Oberfläche,
/// die daraus einen verständlichen Satz in der Sprache des Nutzers macht.
#[derive(Debug, Clone, PartialEq)]
pub enum BackupError {
    /// Gar kein Nocturne-Backup (fremde Datei).
    NotBackup,
    /// Von einer neueren App-Version: erst die App aktualisieren.
    TooNew,
    /// Ein Nocturne-Backup, aber beschädigt oder unvollständig.
    Corrupt(String),
    /// Einspielen fehlgeschlagen (z. B. Speicher voll). Nichts wurde geändert.
    Failed(String),
}

impl BackupError {
    pub fn code(&self) -> String {
        match self {
            BackupError::NotBackup => "not_backup".into(),
            BackupError::TooNew => "too_new".into(),
            BackupError::Corrupt(m) => format!("corrupt:{m}"),
            BackupError::Failed(m) => format!("failed:{m}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Sichern
// ---------------------------------------------------------------------------

/// Klingt der Schlüssel eines Merkzettels nach Zugangsdaten? Solche gehen
/// nie ins Backup und werden beim Einspielen verworfen.
fn is_sensitive_key(key: &str) -> bool {
    let k = key.to_lowercase();
    ["password", "passwort", "token", "secret", "credential", "session", "auth", "salt", "apikey", "api_key"]
        .iter()
        .any(|w| k.contains(w))
}

/// Was zu den Testdaten des Jahresrückblicks (Debug-Werkzeug) gehört. Die
/// gehören nicht ins Backup: Nach dem Einspielen hätten sie neue IDs, und
/// „Testdaten entfernen“ träfe dann die falschen Zeilen.
struct TestData {
    /// ID-Bereiche in `plays` und `radio_listens` (`lo == 0`: keine).
    plays: (i64, i64),
    radio: (i64, i64),
    /// Zeitpunkt des Erzeugens. Rückblicke, die SEITDEM gespeichert wurden,
    /// sind aus Testdaten gerechnet (so räumt sie auch
    /// `db::clear_test_listening` weg) und kommen ebenfalls nicht mit –
    /// sonst stünde nach dem Einspielen ein erfundener Rückblick als echt da.
    reviews_since: Option<i64>,
}

fn test_data(c: &Connection) -> TestData {
    let marker: Option<String> = c
        .query_row("SELECT value FROM meta WHERE key = ?1", [db::TEST_DATA_KEY], |r| r.get(0))
        .ok();
    let n: Vec<i64> = marker.unwrap_or_default().split(',').filter_map(|p| p.parse().ok()).collect();
    if n.len() == 5 {
        TestData { plays: (n[0], n[1]), radio: (n[2], n[3]), reviews_since: Some(n[4]) }
    } else {
        TestData { plays: (0, -1), radio: (0, -1), reviews_since: None }
    }
}

impl TestData {
    fn is_test_review(&self, created_at: i64) -> bool {
        self.reviews_since.is_some_and(|since| created_at >= since)
    }
}

fn in_range(id: i64, (lo, hi): (i64, i64)) -> bool {
    lo > 0 && id >= lo && id <= hi
}

/// Liest alles, was ins Backup gehört, aus der Datenbank. `settings` und
/// `dsp` kommen vom Aufrufer (liegen im RAM bzw. in eigenen Dateien).
pub fn collect_on(c: &Connection, settings: Option<AppSettings>, dsp: Option<DspConfig>) -> Result<BackupData> {
    let test = test_data(c);
    // Zeilen, die sich nicht getippt lesen lassen: unverändert mitnehmen
    // (siehe `BackupData::raw_rows`). NICHTS wird still weggelassen; ein
    // echter Lesefehler lässt das Backup scheitern (mit Meldung).
    let mut raw: Vec<BRawRow> = Vec::new();

    // Merkzettel (ohne Zugangsdaten-ähnliche Schlüssel). Der Schlüssel ist
    // per WHERE schon `pref:…`; nur der WERT kann unlesbar (kein Text) sein.
    let mut prefs = BTreeMap::new();
    {
        let mut stmt = c.prepare("SELECT key, value FROM meta WHERE substr(key, 1, 5) = 'pref:' ORDER BY key")?;
        let rows = stmt.query_map([], |r| {
            typed_or_raw(r, 0, 2, |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        })?;
        for row in rows {
            match row? {
                Read::Typed((k, v)) => {
                    let k = k[PREF_PREFIX.len()..].to_owned();
                    if !is_sensitive_key(&k) {
                        prefs.insert(k, v);
                    }
                }
                Read::Raw(values) => {
                    let sensitive = match &values[0] {
                        RawValue::Text(k) => is_sensitive_key(k.get(PREF_PREFIX.len()..).unwrap_or("")),
                        // Schlüssel ohne Text kann kein gültiger Merkzettel sein.
                        _ => true,
                    };
                    if !sensitive {
                        raw.push(BRawRow { table: "meta".into(), values });
                    }
                }
            }
        }
    }

    // Hörverlauf; Titel-Spalten nur einmal je Titel. Spalten nach `id` in
    // derselben Folge wie `RAW_TABLES["plays"]`.
    let mut tracks: Vec<BTrack> = Vec::new();
    let mut index: HashMap<BTrack, u32> = HashMap::new();
    let mut plays = Vec::new();
    {
        let mut stmt = c.prepare(
            "SELECT id, track_id, title, artist, artist_id, album, album_id, cover_art_id,
                    played_at, listened_secs, track_json, counted, genre, year
             FROM plays ORDER BY played_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            let id = r.get::<_, i64>(0)?;
            let read = typed_or_raw(r, 1, 13, |r| {
                let t = BTrack {
                    track_id: r.get(1)?,
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    artist_id: r.get(4)?,
                    album: r.get(5)?,
                    album_id: r.get(6)?,
                    cover_art_id: r.get(7)?,
                    json: r.get(10)?,
                };
                Ok((
                    t,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, bool>(11)?,
                    r.get::<_, Option<String>>(12)?,
                    db::small_year(r.get_ref(13)?),
                ))
            })?;
            Ok((id, read))
        })?;
        for row in rows {
            let (id, read) = row?;
            if in_range(id, test.plays) {
                continue;
            }
            let (t, at, secs, counted, genre, year) = match read {
                Read::Typed(v) => v,
                Read::Raw(values) => {
                    raw.push(BRawRow { table: "plays".into(), values });
                    continue;
                }
            };
            let idx = match index.get(&t) {
                Some(&i) => i,
                None => {
                    let i = tracks.len() as u32;
                    index.insert(t.clone(), i);
                    tracks.push(t);
                    i
                }
            };
            plays.push(BPlay { track: idx, played_at: at, secs, counted, genre, year });
        }
    }

    let mut radio_listens = Vec::new();
    {
        let mut stmt = c.prepare(
            "SELECT id, station_id, station_name, secs, listened_at FROM radio_listens ORDER BY listened_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            let id = r.get::<_, i64>(0)?;
            let read = typed_or_raw(r, 1, 4, |r| {
                Ok(BRadio { station_id: r.get(1)?, station_name: r.get(2)?, secs: r.get(3)?, listened_at: r.get(4)? })
            })?;
            Ok((id, read))
        })?;
        for row in rows {
            let (id, read) = row?;
            if in_range(id, test.radio) {
                continue;
            }
            match read {
                Read::Typed(b) => radio_listens.push(b),
                Read::Raw(values) => raw.push(BRawRow { table: "radio_listens".into(), values }),
            }
        }
    }

    let year_reviews = query_table(c, "year_reviews", "year", &mut raw, |r| {
        Ok(BYearReview { year: r.get(0)?, json: r.get(1)?, created_at: r.get(2)? })
    })?
    .into_iter()
    .filter(|r| !test.is_test_review(r.created_at))
    .collect();
    // Auch rohe Rückblicke aus Testdaten nicht mitnehmen (Spalte 2 = created_at).
    raw.retain(|r| {
        !(r.table == "year_reviews" && matches!(r.values.get(2), Some(RawValue::Int(at)) if test.is_test_review(*at)))
    });
    let smart_playlists = query_table(c, "smart_playlists", "created_at, id", &mut raw, |r| {
        Ok(BSmart { id: r.get(0)?, json: r.get(1)?, created_at: r.get(2)? })
    })?;
    let library_pins = query_table(
        c,
        "library_pins",
        "position, created_at",
        &mut raw,
        |r| {
            Ok(BPin {
                kind: r.get(0)?,
                item_id: r.get(1)?,
                name: r.get(2)?,
                cover_art_id: r.get(3)?,
                position: r.get(4)?,
                created_at: r.get(5)?,
            })
        },
    )?;
    let playlist_folders = query_table(c, "playlist_folders", "position, created_at", &mut raw, |r| {
        Ok(BFolder { id: r.get(0)?, name: r.get(1)?, position: r.get(2)?, created_at: r.get(3)? })
    })?;
    let playlist_folder_items = query_table(c, "playlist_folder_items", "folder_id, position", &mut raw, |r| {
        Ok(BFolderItem { playlist_id: r.get(0)?, folder_id: r.get(1)?, position: r.get(2)? })
    })?;
    let pinned_playlists = query_table(c, "pinned_playlists", "id", &mut raw, |r| {
        Ok(BPinnedPlaylist { id: r.get(0)?, name: r.get(1)? })
    })?;
    let pending_edits = query_table(
        c,
        "pending_edits",
        "id",
        &mut raw,
        |r| {
            Ok(BPendingEdit {
                action: r.get(0)?,
                kind: r.get(1)?,
                item_id: r.get(2)?,
                value: r.get(3)?,
                created_at: r.get(4)?,
                attempts: r.get(5)?,
            })
        },
    )?;

    Ok(BackupData {
        settings,
        dsp,
        prefs: Some(prefs),
        tracks: Some(tracks),
        plays: Some(plays),
        radio_listens: Some(radio_listens),
        year_reviews: Some(year_reviews),
        smart_playlists: Some(smart_playlists),
        library_pins: Some(library_pins),
        playlist_folders: Some(playlist_folders),
        playlist_folder_items: Some(playlist_folder_items),
        pinned_playlists: Some(pinned_playlists),
        pending_edits: Some(pending_edits),
        // Ohne Rohzeilen bleibt das Feld weg: Dateien und Fingerabdruck sehen
        // dann genau aus wie bisher.
        raw_rows: (!raw.is_empty()).then_some(raw),
    })
}

/// Alle Zeilen einer Tabelle, Spalten in der Folge aus [`RAW_TABLES`].
/// Unlesbare Zeilen landen roh in `raw` (nicht mehr übersprungen).
/// `table` und `order` sind feste Texte aus diesem Modul, nie Eingaben.
fn query_table<T>(
    c: &Connection,
    table: &str,
    order: &str,
    raw: &mut Vec<BRawRow>,
    mut f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let cols = raw_columns(table).ok_or_else(|| anyhow::anyhow!("unbekannte Tabelle {table}"))?;
    let mut stmt = c.prepare(&format!("SELECT {} FROM {table} ORDER BY {order}", cols.join(", ")))?;
    let rows = stmt.query_map([], |r| typed_or_raw(r, 0, cols.len(), &mut f))?;
    let mut out = Vec::new();
    for row in rows {
        match row? {
            Read::Typed(t) => out.push(t),
            Read::Raw(values) => raw.push(BRawRow { table: table.to_owned(), values }),
        }
    }
    Ok(out)
}

/// Fingerabdruck des INHALTS (ohne Zeitstempel der Datei). Gleicher Inhalt
/// = gleicher Abdruck -> das automatische Backup schreibt dann nichts
/// („nur bei Änderungen“). MD5 genügt: Es geht um Gleichheit, nicht um
/// Sicherheit (und die Bibliothek ist für die Subsonic-Anmeldung schon da).
pub fn fingerprint(data: &BackupData) -> Result<String> {
    Ok(hex::encode(Md5::digest(serde_json::to_vec(data)?)))
}

/// Erzeugt die komplette Backup-Datei und ihren Fingerabdruck.
pub fn export_on(
    c: &Connection,
    settings: Option<AppSettings>,
    dsp: Option<DspConfig>,
    now: i64,
) -> Result<(Vec<u8>, String)> {
    encode(collect_on(c, settings, dsp)?, now)
}

/// Fingerabdruck und Datei aus dem gesammelten Inhalt. Braucht KEINE
/// Datenbank – deshalb läuft es in [`export_current`] erst nach dem Lesen,
/// ohne die Datenbank-Sperre zu halten.
pub fn encode(data: BackupData, now: i64) -> Result<(Vec<u8>, String)> {
    let fp = fingerprint(&data)?;
    let file = BackupFile { format: FORMAT.into(), version: VERSION, created_at: now, db_schema: db::SCHEMA_VERSION, data };
    Ok((serde_json::to_vec(&file)?, fp))
}

// ---------------------------------------------------------------------------
// Prüfen
// ---------------------------------------------------------------------------

/// Liest und prüft eine Backup-Datei vollständig. Erst wenn das klappt, wird
/// irgendetwas geändert.
pub fn parse(bytes: &[u8]) -> Result<BackupFile, BackupError> {
    if bytes.len() > MAX_BYTES {
        return Err(BackupError::Corrupt("zu groß".into()));
    }
    // Erst nur Kennung und Fassung lesen: Eine fremde Datei soll „kein
    // Backup“ heißen, nicht „beschädigt“.
    #[derive(Deserialize)]
    struct Head {
        format: Option<String>,
        version: Option<u32>,
    }
    let head: Head = match serde_json::from_slice(bytes) {
        Ok(h) => h,
        Err(_) => {
            // Abgeschnittenes Nocturne-Backup (Abbruch beim Schreiben):
            // Die Kennung steht ganz vorn, die Datei endet aber mittendrin.
            let start = &bytes[..bytes.len().min(256)];
            let ours = start.windows(FORMAT.len()).any(|w| w == FORMAT.as_bytes());
            return Err(if ours { BackupError::Corrupt("unvollständig".into()) } else { BackupError::NotBackup });
        }
    };
    if head.format.as_deref() != Some(FORMAT) {
        return Err(BackupError::NotBackup);
    }
    match head.version {
        Some(v) if v > VERSION => return Err(BackupError::TooNew),
        Some(v) if v >= 1 => {}
        _ => return Err(BackupError::Corrupt("Fassung fehlt".into())),
    }
    let mut file: BackupFile =
        serde_json::from_slice(bytes).map_err(|e| BackupError::Corrupt(e.to_string()))?;
    validate(&mut file.data)?;
    Ok(file)
}

/// Prüft den Inhalt und bereinigt Harmloses (zu viele Pins, Zugangsdaten-
/// ähnliche Merkzettel). Echte Widersprüche (Verweis ins Leere, unbekannte
/// Art) gelten als beschädigt -> es wird nichts eingespielt.
fn validate(d: &mut BackupData) -> Result<(), BackupError> {
    let bad = |m: &str| Err(BackupError::Corrupt(m.to_owned()));

    let n_tracks = d.tracks.as_ref().map_or(0, Vec::len);
    if let Some(tracks) = &d.tracks {
        if tracks.iter().any(|t| t.track_id.is_empty()) {
            return bad("Titel ohne ID");
        }
    }
    if let Some(plays) = &d.plays {
        if plays.iter().any(|p| p.track as usize >= n_tracks) {
            return bad("Wiedergabe ohne Titel");
        }
        if plays.iter().any(|p| p.secs < 0 || p.secs > u32::MAX as i64) {
            return bad("Hördauer");
        }
    }
    if let Some(radio) = &d.radio_listens {
        if radio.iter().any(|r| r.station_id.is_empty() || r.secs < 0) {
            return bad("Radio");
        }
    }
    if let Some(reviews) = &d.year_reviews {
        for r in reviews {
            if !(1..=9999).contains(&r.year) || serde_json::from_str::<serde_json::Value>(&r.json).is_err() {
                return bad("Jahresrückblick");
            }
        }
    }
    if let Some(smart) = &d.smart_playlists {
        for s in smart {
            match serde_json::from_str::<crate::api::smart::SmartPlaylist>(&s.json) {
                Ok(p) if !s.id.is_empty() && p.id == s.id => {}
                _ => return bad("Smart-Playlist"),
            }
        }
    }
    if let Some(pins) = d.library_pins.as_mut() {
        if pins.iter().any(|p| !matches!(p.kind.as_str(), "playlist" | "smart" | "album" | "artist")) {
            return bad("Pin");
        }
        pins.sort_by_key(|p| (p.position, p.created_at));
        pins.truncate(db::MAX_PINS);
    }
    match (&d.playlist_folders, d.playlist_folder_items.as_mut()) {
        (Some(folders), Some(items)) => {
            // Zuordnungen zu einem Ordner, den es nicht gibt, sind wertlos
            // (würden nie angezeigt) – weglassen statt alles abzulehnen.
            items.retain(|i| folders.iter().any(|f| f.id == i.folder_id));
        }
        (None, Some(items)) if !items.is_empty() => return bad("Ordner fehlen"),
        _ => {}
    }
    if let Some(folders) = &d.playlist_folders {
        if folders.iter().any(|f| f.id.is_empty() || f.name.trim().is_empty()) {
            return bad("Ordner");
        }
    }
    if let Some(edits) = &d.pending_edits {
        for e in edits {
            let ok_kind = matches!(e.kind.as_str(), "track" | "album" | "artist");
            let ok_value = match e.action.as_str() {
                "star" => (0..=1).contains(&e.value),
                "rating" => (0..=5).contains(&e.value),
                _ => false,
            };
            if !ok_kind || !ok_value || e.item_id.is_empty() {
                return bad("vorgemerkte Änderung");
            }
        }
    }
    if let Some(prefs) = d.prefs.as_mut() {
        prefs.retain(|k, v| !k.is_empty() && k.len() <= 200 && v.len() <= 1_000_000 && !is_sensitive_key(k));
    }
    if let Some(raw) = d.raw_rows.as_mut() {
        for row in raw.iter() {
            // Nur bekannte Tabellen mit passender Spaltenzahl.
            match raw_columns(&row.table) {
                Some(cols) if cols.len() == row.values.len() => {}
                _ => return bad("Rohzeile"),
            }
            // `meta` nur für Merkzettel: Sonst könnte eine Datei interne
            // Merker (Testdaten-Markierung, Fingerabdruck …) setzen.
            if row.table == "meta" {
                match &row.values[0] {
                    RawValue::Text(k) if k.starts_with(PREF_PREFIX) && k.len() > PREF_PREFIX.len() && k.len() <= 205 => {}
                    _ => return bad("Rohzeile Merkzettel"),
                }
            }
        }
        // Wie bei den getippten Merkzetteln: Zugangsdaten-ähnliche Schlüssel
        // kommen nie hinein (eine echte Datei enthält sie ohnehin nicht).
        raw.retain(|r| match (r.table.as_str(), &r.values[0]) {
            ("meta", RawValue::Text(k)) => !is_sensitive_key(&k[PREF_PREFIX.len()..]),
            _ => true,
        });
        // Pin-Obergrenze gilt für getippte und rohe Pins zusammen.
        let mut room = db::MAX_PINS.saturating_sub(d.library_pins.as_ref().map_or(0, Vec::len));
        raw.retain(|r| {
            if r.table != "library_pins" {
                return true;
            }
            let keep = room > 0;
            room = room.saturating_sub(1);
            keep
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Einspielen
// ---------------------------------------------------------------------------

/// Fügt die roh gesicherten Zeilen von `table` wieder ein (siehe
/// `BackupData::raw_rows`). Tabelle und Spalten stammen aus [`RAW_TABLES`],
/// nie aus der Datei; die Werte gehen als Parameter hinein.
fn insert_raw(tx: &Connection, d: &BackupData, table: &str) -> Result<()> {
    let Some(raw) = &d.raw_rows else { return Ok(()) };
    let cols = raw_columns(table).ok_or_else(|| anyhow::anyhow!("unbekannte Tabelle {table}"))?;
    let marks: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
    let mut stmt =
        tx.prepare(&format!("INSERT INTO {table} ({}) VALUES ({})", cols.join(", "), marks.join(", ")))?;
    for r in raw.iter().filter(|r| r.table == table) {
        stmt.execute(rusqlite::params_from_iter(r.values.iter().map(RawValue::to_sql)))?;
    }
    Ok(())
}

/// Ersetzt die Datenbank-Teile in EINER Transaktion. Scheitert eine einzige
/// Zeile, wird alles zurückgerollt (die Transaktion endet ohne `commit`).
/// Teile, die in der Datei fehlen (`None`), bleiben unberührt. Rohe Zeilen
/// einer Tabelle werden nur eingefügt, wenn ihr Teil ersetzt wird.
pub fn apply_on(c: &Connection, d: &BackupData) -> Result<()> {
    let tx = c.unchecked_transaction()?;

    if let Some(prefs) = &d.prefs {
        tx.execute("DELETE FROM meta WHERE substr(key, 1, 5) = 'pref:'", [])?;
        let mut stmt = tx.prepare("INSERT INTO meta (key, value) VALUES (?1, ?2)")?;
        for (k, v) in prefs {
            stmt.execute(params![format!("{PREF_PREFIX}{k}"), v])?;
        }
        insert_raw(&tx, d, "meta")?;
    }
    if let Some(plays) = &d.plays {
        let tracks = d.tracks.as_deref().unwrap_or_default();
        tx.execute("DELETE FROM plays", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO plays (track_id, title, artist, artist_id, album, album_id, cover_art_id,
                                played_at, listened_secs, track_json, counted, genre, year)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )?;
        for p in plays {
            let t = &tracks[p.track as usize];
            stmt.execute(params![
                t.track_id, t.title, t.artist, t.artist_id, t.album, t.album_id, t.cover_art_id,
                p.played_at, p.secs, t.json, p.counted, p.genre, p.year
            ])?;
        }
        insert_raw(&tx, d, "plays")?;
    }
    if let Some(radio) = &d.radio_listens {
        tx.execute("DELETE FROM radio_listens", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO radio_listens (station_id, station_name, secs, listened_at) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for r in radio {
            stmt.execute(params![r.station_id, r.station_name, r.secs, r.listened_at])?;
        }
        insert_raw(&tx, d, "radio_listens")?;
    }
    if d.plays.is_some() || d.radio_listens.is_some() {
        // Die Testdaten-Markierung zeigt auf alte Zeilen-IDs, die es nicht
        // mehr gibt. Bliebe sie, träfe „Testdaten entfernen“ echte Zeilen.
        tx.execute("DELETE FROM meta WHERE key = ?1", [db::TEST_DATA_KEY])?;
    }
    if let Some(reviews) = &d.year_reviews {
        tx.execute("DELETE FROM year_reviews", [])?;
        let mut stmt = tx.prepare("INSERT INTO year_reviews (year, json, created_at) VALUES (?1, ?2, ?3)")?;
        for r in reviews {
            stmt.execute(params![r.year, r.json, r.created_at])?;
        }
        insert_raw(&tx, d, "year_reviews")?;
    }
    if let Some(smart) = &d.smart_playlists {
        tx.execute("DELETE FROM smart_playlists", [])?;
        let mut stmt = tx.prepare("INSERT INTO smart_playlists (id, json, created_at) VALUES (?1, ?2, ?3)")?;
        for s in smart {
            stmt.execute(params![s.id, s.json, s.created_at])?;
        }
        insert_raw(&tx, d, "smart_playlists")?;
    }
    if let Some(pins) = &d.library_pins {
        tx.execute("DELETE FROM library_pins", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO library_pins (kind, item_id, name, cover_art_id, position, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        // Positionen lückenlos neu vergeben (die Datei könnte Lücken haben).
        for (i, p) in pins.iter().enumerate() {
            stmt.execute(params![p.kind, p.item_id, p.name, p.cover_art_id, i as i64, p.created_at])?;
        }
        insert_raw(&tx, d, "library_pins")?;
    }
    if let Some(folders) = &d.playlist_folders {
        tx.execute("DELETE FROM playlist_folder_items", [])?;
        tx.execute("DELETE FROM playlist_folders", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO playlist_folders (id, name, position, created_at) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for f in folders {
            stmt.execute(params![f.id, f.name.trim(), f.position, f.created_at])?;
        }
        insert_raw(&tx, d, "playlist_folders")?;
    }
    if let Some(items) = &d.playlist_folder_items {
        tx.execute("DELETE FROM playlist_folder_items", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO playlist_folder_items (playlist_id, folder_id, position) VALUES (?1, ?2, ?3)",
        )?;
        for i in items {
            stmt.execute(params![i.playlist_id, i.folder_id, i.position])?;
        }
        insert_raw(&tx, d, "playlist_folder_items")?;
    }
    if let Some(pinned) = &d.pinned_playlists {
        tx.execute("DELETE FROM pinned_playlists", [])?;
        let mut stmt = tx.prepare("INSERT INTO pinned_playlists (id, name) VALUES (?1, ?2)")?;
        for p in pinned {
            stmt.execute(params![p.id, p.name])?;
        }
        insert_raw(&tx, d, "pinned_playlists")?;
    }
    if let Some(edits) = &d.pending_edits {
        tx.execute("DELETE FROM pending_edits", [])?;
        let mut stmt = tx.prepare(
            "INSERT INTO pending_edits (action, kind, item_id, value, created_at, attempts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for e in edits {
            stmt.execute(params![e.action, e.kind, e.item_id, e.value, e.created_at, e.attempts])?;
        }
        // Die Bibliothekskopie soll die wiederhergestellten Bewertungen und
        // Favoriten sofort zeigen (Smart-Playlists rechnen darauf).
        db::apply_pending_to_library_on(&tx)?;
        // Rohe Vormerkungen ERST danach: `apply_pending_to_library_on` liest
        // getippt und scheiterte an genau diesen Zeilen – das ganze
        // Wiederherstellen fiele dann aus.
        insert_raw(&tx, d, "pending_edits")?;
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Für Android (über JNI): mit der App-Datenbank und den App-Dateien
// ---------------------------------------------------------------------------

/// Fingerabdruck des zuletzt erzeugten, aber noch nicht bestätigten Backups.
/// Erst wenn Android die Datei vollständig geschrieben hat
/// ([`mark_saved`]), gilt er als „gesichert“. Scheitert das Schreiben, bleibt
/// der alte Abdruck – der nächste Lauf versucht es erneut.
static PENDING_FP: Mutex<Option<String>> = Mutex::new(None);

/// Ergebnis von [`export_current`].
pub enum Export {
    /// Seit dem letzten erfolgreichen Backup hat sich nichts geändert.
    Unchanged,
    Data(Vec<u8>),
}

/// Erzeugt das Backup aus dem aktuellen Stand der App. `force` = auch ohne
/// Änderung („Jetzt sichern“, neuer Ordner).
pub fn export_current(force: bool) -> Result<Export> {
    let settings = crate::api::settings::current();
    let dsp = crate::api::dsp::get_dsp_config();
    // Die Datenbank-Sperre NUR fürs Lesen halten. WARUM? JSON erzeugen und
    // MD5 rechnen dauert bei langem Verlauf spürbar; so lange stünden sonst
    // auch Wiedergabe-Dienst (Position, Verlauf) und Oberfläche still.
    let data = db::with(|c| collect_on(c, Some(settings), Some(dsp)))?;
    let (bytes, fp) = encode(data, db::now_secs())?;
    if !force && db::get_meta(FINGERPRINT_KEY)?.as_deref() == Some(fp.as_str()) {
        return Ok(Export::Unchanged);
    }
    *PENDING_FP.lock().unwrap_or_else(|e| e.into_inner()) = Some(fp);
    Ok(Export::Data(bytes))
}

/// Android meldet: Die zuletzt erzeugte Datei liegt vollständig im Ordner.
pub fn mark_saved() -> Result<()> {
    if let Some(fp) = PENDING_FP.lock().unwrap_or_else(|e| e.into_inner()).take() {
        db::set_meta(FINGERPRINT_KEY, &fp)?;
    }
    Ok(())
}

/// Spielt ein Backup ein (siehe Modul-Kommentar „Sicher einspielen“).
pub fn restore_bytes(bytes: &[u8]) -> Result<(), BackupError> {
    let mut data = parse(bytes)?.data;
    // Gerätebezogen: Wo die Downloads liegen (intern/SD-Karte), hängt an
    // DIESEM Gerät und seinen vorhandenen Downloads, nicht am Backup.
    if let Some(s) = data.settings.as_mut() {
        s.downloads_on_sd_card = crate::api::settings::current().downloads_on_sd_card;
    }

    let fail = |e: anyhow::Error| BackupError::Failed(e.to_string());
    let mut staged: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    let prepared: Result<()> = (|| {
        if let Some(s) = &data.settings {
            let path = crate::api::settings::settings_path()?;
            staged.push((storage::stage_json(&path, s)?, path));
        }
        if let Some(d) = &data.dsp {
            let path = crate::api::dsp::config_path()?;
            staged.push((storage::stage_json(&path, d)?, path));
        }
        db::with(|c| apply_on(c, &data))
    })();
    if let Err(e) = prepared {
        for (s, _) in &staged {
            storage::discard_staged(s);
        }
        return Err(fail(e));
    }
    // Ab hier ist die Datenbank ersetzt. Das Umbenennen ist ein einziger
    // Schritt im selben Ordner; klappt es wider Erwarten nicht, wird die
    // Datei direkt (ebenfalls absturzsicher) geschrieben.
    for (s, p) in &staged {
        if storage::commit_staged(s, p).is_err() {
            storage::discard_staged(s);
            let _ = match p.file_name().and_then(|n| n.to_str()) {
                Some("dsp.json") => data.dsp.as_ref().map(|d| storage::write_json(p, d)),
                _ => data.settings.as_ref().map(|v| storage::write_json(p, v)),
            };
        }
    }
    if let Some(s) = data.settings.take() {
        crate::api::settings::replace_in_memory(s);
    }
    if let Some(d) = data.dsp.take() {
        crate::api::dsp::replace_in_memory(d);
    }
    // Der nächste automatische Lauf sichert den neuen Stand in jedem Fall.
    let _ = db::delete_meta(FINGERPRINT_KEY);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Track;

    fn track(id: &str, artist: &str) -> Track {
        Track { id: id.into(), title: format!("Titel {id}"), artist: Some(artist.into()), ..Default::default() }
    }

    /// Eine Datenbank mit von allem etwas.
    fn filled() -> Connection {
        let c = db::test_connection();
        let play = |t: &Track, secs: u32, at: i64, counted: bool| {
            c.execute(
                "INSERT INTO plays (track_id, title, artist, played_at, listened_secs, track_json, counted, genre, year)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'Jazz', 1959)",
                params![t.id, t.title, t.artist, at, secs, serde_json::to_string(t).unwrap(), counted],
            )
            .unwrap();
        };
        for i in 0..50 {
            play(&track("1", "A"), 200, 1_000 + i, true);
        }
        play(&track("2", "B"), 40, 5_000, false);
        c.execute_batch(
            "INSERT INTO radio_listens (station_id, station_name, secs, listened_at) VALUES ('r1', 'Sender', 600, 7000);
             INSERT INTO year_reviews (year, json, created_at) VALUES (2025, '{\"a\":1}', 9);
             INSERT INTO smart_playlists (id, json, created_at) VALUES ('sp1', '{\"id\":\"sp1\",\"name\":\"Jazz\"}', 3);
             INSERT INTO library_pins (kind, item_id, name, cover_art_id, position, created_at) VALUES ('album', 'al1', 'Album', 'c1', 0, 4);
             INSERT INTO playlist_folders (id, name, position, created_at) VALUES ('f1', 'Sport', 0, 5);
             INSERT INTO playlist_folder_items (playlist_id, folder_id, position) VALUES ('pl1', 'f1', 0);
             INSERT INTO pinned_playlists (id, name) VALUES ('pl1', 'Mix');
             INSERT INTO pending_edits (action, kind, item_id, value, created_at, attempts) VALUES ('rating', 'track', '1', 4, 6, 1);
             INSERT INTO meta (key, value) VALUES ('pref:library.view.albums', 'grid');
             INSERT INTO meta (key, value) VALUES ('pref:search.recent', '[\"miles\"]');
             -- Dinge, die NIE ins Backup dürfen:
             INSERT INTO meta (key, value) VALUES ('pref:server.password', 'geheim-passwort-123');
             INSERT INTO meta (key, value) VALUES ('pref:plex.auth_token', 'geheim-token-456');
             INSERT INTO meta (key, value) VALUES ('library_synced_at', '123');
             INSERT INTO pending_scrobbles (track_id, time_ms) VALUES ('geheim-scrobble', 1);
             INSERT INTO downloads (track_id, track_json, added_at) VALUES ('geheim-download', '{}', 1);
             INSERT INTO library (track_id, track_json) VALUES ('geheim-library', '{}');",
        )
        .unwrap();
        c
    }

    fn count(c: &Connection, table: &str) -> i64 {
        c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    /// Hin und zurück: Alles, was hinein gehört, kommt identisch wieder.
    #[test]
    fn export_and_import_round_trip() {
        let src = filled();
        let mut settings = AppSettings::default();
        settings.accent_color = 0xFF112233;
        settings.swipes.track_rows.left_long = crate::api::settings::SwipeAction::Rate;
        let mut dsp = DspConfig::default();
        dsp.eq.enabled = true;
        dsp.eq.preamp_db = -3.0;
        let (bytes, fp) = export_on(&src, Some(settings.clone()), Some(dsp.clone()), 42).unwrap();

        let file = parse(&bytes).unwrap();
        assert_eq!(file.version, VERSION);
        assert_eq!(file.created_at, 42);
        // Jeder Titel nur einmal, obwohl 50-mal gehört.
        assert_eq!(file.data.tracks.as_ref().unwrap().len(), 2);
        assert_eq!(file.data.settings.as_ref(), Some(&settings));
        assert_eq!(file.data.dsp.as_ref(), Some(&dsp));

        let dst = db::test_connection();
        // Vorhandenes im Ziel wird ersetzt, nicht ergänzt.
        dst.execute("INSERT INTO library_pins (kind, item_id, name, position, created_at) VALUES ('artist', 'x', 'X', 0, 1)", [])
            .unwrap();
        apply_on(&dst, &file.data).unwrap();
        for table in [
            "plays",
            "radio_listens",
            "year_reviews",
            "smart_playlists",
            "library_pins",
            "playlist_folders",
            "playlist_folder_items",
            "pinned_playlists",
            "pending_edits",
        ] {
            assert_eq!(count(&dst, table), count(&src, table), "{table}");
        }
        // Nicht enthalten: Downloads, Bibliothek, Scrobble-Postausgang.
        assert_eq!(count(&dst, "downloads"), 0);
        assert_eq!(count(&dst, "library"), 0);
        assert_eq!(count(&dst, "pending_scrobbles"), 0);
        // Spalten identisch (auch Genre/Jahr/counted).
        let rows = |c: &Connection| -> Vec<(String, i64, i64, bool, Option<String>, Option<i64>, String)> {
            c.prepare(
                "SELECT track_id, played_at, listened_secs, counted, genre, year, track_json FROM plays ORDER BY played_at, id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        assert_eq!(rows(&dst), rows(&src));
        let view: String =
            dst.query_row("SELECT value FROM meta WHERE key = 'pref:library.view.albums'", [], |r| r.get(0)).unwrap();
        assert_eq!(view, "grid");

        // Gleicher Inhalt -> gleicher Fingerabdruck (Grundlage für „nur bei
        // Änderungen“), auch wenn die Datei einen anderen Zeitstempel hat.
        let (_, fp2) = export_on(&dst, Some(settings.clone()), Some(dsp.clone()), 99).unwrap();
        assert_eq!(fp, fp2);
        dst.execute("INSERT INTO radio_listens (station_id, secs, listened_at) VALUES ('r2', 5, 8000)", []).unwrap();
        let (_, fp3) = export_on(&dst, Some(settings), Some(dsp), 99).unwrap();
        assert_ne!(fp, fp3, "Änderung -> neuer Abdruck");
    }

    /// Zugangsdaten und Server-Daten dürfen in KEINER Form in der Datei stehen.
    #[test]
    fn backup_contains_no_credentials() {
        let src = filled();
        let (bytes, _) = export_on(&src, Some(AppSettings::default()), Some(DspConfig::default()), 1).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        for secret in [
            "geheim-passwort-123",
            "geheim-token-456",
            "server.password",
            "auth_token",
            "geheim-scrobble",
            "geheim-download",
            "geheim-library",
            "library_synced_at",
            "session",
        ] {
            assert!(!text.contains(secret), "{secret} steht im Backup");
        }
        // Auch eine manipulierte Datei schmuggelt keinen solchen Merkzettel hinein.
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["data"]["prefs"]["login.token"] = "x".into();
        let parsed = parse(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(!parsed.data.prefs.unwrap().contains_key("login.token"));
    }

    /// Kaputte oder fremde Dateien: klare Fehlerart und KEINE Änderung.
    #[test]
    fn broken_or_foreign_files_change_nothing() {
        let src = filled();
        let (bytes, _) = export_on(&src, None, None, 1).unwrap();

        assert_eq!(parse(b"\x89PNG\r\n\x1a\n").unwrap_err(), BackupError::NotBackup);
        assert_eq!(parse(br#"{"format":"anderes-programm","version":1}"#).unwrap_err(), BackupError::NotBackup);
        assert_eq!(parse(br#"{"name":"x"}"#).unwrap_err(), BackupError::NotBackup);
        assert_eq!(
            parse(br#"{"format":"nocturne-backup","version":99,"data":{}}"#).unwrap_err(),
            BackupError::TooNew
        );
        // Mitten im Schreiben abgebrochen.
        assert!(matches!(parse(&bytes[..bytes.len() / 2]).unwrap_err(), BackupError::Corrupt(_)));
        // Verweis ins Leere.
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        v["data"]["plays"][0]["t"] = 999.into();
        assert!(matches!(parse(&serde_json::to_vec(&v).unwrap()).unwrap_err(), BackupError::Corrupt(_)));
        // Unbekannte Art.
        let mut v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        v["data"]["library_pins"][0]["kind"] = "../../etc".into();
        assert!(matches!(parse(&serde_json::to_vec(&v).unwrap()).unwrap_err(), BackupError::Corrupt(_)));

        // Die Prüfung ist bestanden, aber die Datenbank lehnt mitten im
        // Einspielen ab (doppelter Schlüssel): Alles wird zurückgerollt.
        let dst = filled();
        let before = count(&dst, "plays");
        let mut file = parse(&bytes).unwrap();
        let pin = file.data.library_pins.as_ref().unwrap()[0].clone();
        file.data.library_pins.as_mut().unwrap().push(pin);
        file.data.plays.as_mut().unwrap().truncate(1);
        assert!(apply_on(&dst, &file.data).is_err());
        assert_eq!(count(&dst, "plays"), before, "Hörverlauf unverändert");
        assert_eq!(count(&dst, "library_pins"), 1);
    }

    /// Ältere bzw. schmalere Dateien bleiben lesbar. Diese Datei ist von Hand
    /// geschrieben und hält Fassung 1 fest: Ändert jemand das Format, ohne an
    /// alte Dateien zu denken, schlägt dieser Test fehl.
    #[test]
    fn older_files_stay_readable_and_missing_parts_are_kept() {
        let v1 = r#"{
            "format": "nocturne-backup",
            "version": 1,
            "created_at": 1700000000,
            "data": {
                "tracks": [{"track_id": "t9", "title": "Alt", "json": "{\"id\":\"t9\",\"title\":\"Alt\"}"}],
                "plays": [{"t": 0, "at": 1600000000, "s": 300, "c": true}],
                "settings": {"theme": "Black"}
            }
        }"#;
        let file = parse(v1.as_bytes()).unwrap();
        let s = file.data.settings.clone().unwrap();
        assert_eq!(s.theme, crate::api::settings::ThemeChoice::Black);
        assert_eq!(s.quality_mobile, AppSettings::default().quality_mobile, "fehlende Felder = Standard");

        let dst = filled();
        let pins_before = count(&dst, "library_pins");
        apply_on(&dst, &file.data).unwrap();
        assert_eq!(count(&dst, "plays"), 1);
        // Teile, die die Datei nicht kennt, bleiben wie sie waren.
        assert_eq!(count(&dst, "library_pins"), pins_before);
        assert_eq!(count(&dst, "radio_listens"), 1);
        let view: String =
            dst.query_row("SELECT value FROM meta WHERE key = 'pref:library.view.albums'", [], |r| r.get(0)).unwrap();
        assert_eq!(view, "grid");
    }

    /// Testdaten des Jahresrückblicks gehen nicht ins Backup, und die alte
    /// Markierung verschwindet beim Einspielen.
    #[test]
    fn wrapped_test_data_is_left_out() {
        let c = filled();
        let n = count(&c, "plays");
        // Die letzten beiden Wiedergaben als Testdaten markieren.
        let max: i64 = c.query_row("SELECT MAX(id) FROM plays", [], |r| r.get(0)).unwrap();
        // Testdaten zum Zeitpunkt 10 erzeugt: Der Rückblick 2025 (gespeichert
        // um 9) ist echt, einer von danach (2024, um 20) aus Testdaten.
        c.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            params![db::TEST_DATA_KEY, format!("{},{},0,0,10", max - 1, max)],
        )
        .unwrap();
        c.execute("INSERT INTO year_reviews (year, json, created_at) VALUES (2024, '{}', 20)", []).unwrap();
        let data = collect_on(&c, None, None).unwrap();
        assert_eq!(data.plays.as_ref().unwrap().len() as i64, n - 2);
        let years: Vec<i32> = data.year_reviews.as_ref().unwrap().iter().map(|r| r.year).collect();
        assert_eq!(years, [2025], "Rückblick aus Testdaten gehört nicht ins Backup");
        apply_on(&c, &data).unwrap();
        assert_eq!(count(&c, "plays"), n - 2);
        let marker: i64 =
            c.query_row("SELECT COUNT(*) FROM meta WHERE key = ?1", [db::TEST_DATA_KEY], |r| r.get(0)).unwrap();
        assert_eq!(marker, 0);
    }

    /// Regressionstest: Zeilen, die sich nicht getippt lesen lassen, gingen
    /// früher beim Sichern verloren – und das Einspielen leerte die Tabelle.
    /// Jetzt reisen sie roh mit und stehen danach unverändert wieder da.
    #[test]
    fn unreadable_rows_survive_backup_and_restore() {
        let src = filled();
        src.execute_batch(
            "INSERT INTO plays (track_id, title, played_at, listened_secs, track_json)
                 VALUES ('kaputt', 'Fremd', 4000, 'viel', '{}');
             INSERT INTO radio_listens (station_id, secs, listened_at) VALUES ('r9', 'lang', 9000);
             INSERT INTO meta (key, value) VALUES ('pref:binär', X'00FF10');
             INSERT INTO meta (key, value) VALUES ('pref:geheim.token', X'01');
             INSERT INTO pending_edits (action, kind, item_id, value, created_at) VALUES ('star', 'track', 'z', 'ja', 1);",
        )
        .unwrap();
        let (bytes, _) = export_on(&src, None, None, 1).unwrap();
        let file = parse(&bytes).unwrap();
        let raw = file.data.raw_rows.as_ref().expect("Rohzeilen fehlen");
        let tables: Vec<&str> = raw.iter().map(|r| r.table.as_str()).collect();
        assert_eq!(tables, ["meta", "plays", "radio_listens", "pending_edits"], "Zugangsdaten-Schlüssel bleibt draußen");

        let dst = db::test_connection();
        apply_on(&dst, &file.data).unwrap();
        for table in ["plays", "radio_listens", "pending_edits"] {
            assert_eq!(count(&dst, table), count(&src, table), "{table}");
        }
        let (secs, kind): (String, String) = dst
            .query_row("SELECT listened_secs, typeof(listened_secs) FROM plays WHERE track_id = 'kaputt'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((secs.as_str(), kind.as_str()), ("viel", "text"), "Rohwert unverändert");
        let blob: Vec<u8> = dst.query_row("SELECT value FROM meta WHERE key = 'pref:binär'", [], |r| r.get(0)).unwrap();
        assert_eq!(blob, [0x00, 0xFF, 0x10]);
        let token: i64 =
            dst.query_row("SELECT COUNT(*) FROM meta WHERE key = 'pref:geheim.token'", [], |r| r.get(0)).unwrap();
        assert_eq!(token, 0);
    }

    /// Rohzeilen aus einer manipulierten Datei: nur bekannte Tabellen mit
    /// passender Spaltenzahl, in `meta` nur Merkzettel.
    #[test]
    fn raw_rows_cannot_reach_other_tables() {
        let bad = |row: BRawRow| {
            let mut d = BackupData { raw_rows: Some(vec![row]), ..Default::default() };
            validate(&mut d)
        };
        let t = |s: &str| RawValue::Text(s.into());
        assert!(bad(BRawRow { table: "library".into(), values: vec![t("a"), t("b")] }).is_err());
        assert!(bad(BRawRow { table: "pinned_playlists".into(), values: vec![t("a")] }).is_err());
        assert!(bad(BRawRow { table: "meta".into(), values: vec![t(db::TEST_DATA_KEY), t("1,2,0,0,1")] }).is_err());
        assert!(bad(BRawRow { table: "meta".into(), values: vec![t("pref:x"), RawValue::Int(1)] }).is_ok());
    }

    /// Wiederhergestellte vorgemerkte Bewertungen erscheinen sofort in der
    /// Bibliothekskopie; mehr als 20 Pins werden gekürzt statt abgelehnt.
    #[test]
    fn pending_edits_reach_the_library_and_pins_are_capped() {
        let c = db::test_connection();
        c.execute("INSERT INTO library (track_id, track_json) VALUES ('1', ?1)", [serde_json::to_string(&track("1", "A")).unwrap()])
            .unwrap();
        let mut data = BackupData {
            pending_edits: Some(vec![BPendingEdit {
                action: "rating".into(),
                kind: "track".into(),
                item_id: "1".into(),
                value: 5,
                created_at: 1,
                attempts: 0,
            }]),
            library_pins: Some(
                (0..30)
                    .map(|i| BPin {
                        kind: "album".into(),
                        item_id: format!("a{i}"),
                        name: "A".into(),
                        cover_art_id: None,
                        position: i,
                        created_at: 0,
                    })
                    .collect(),
            ),
            ..Default::default()
        };
        validate(&mut data).unwrap();
        apply_on(&c, &data).unwrap();
        let json: String = c.query_row("SELECT track_json FROM library", [], |r| r.get(0)).unwrap();
        assert_eq!(serde_json::from_str::<Track>(&json).unwrap().user_rating, Some(5));
        assert_eq!(count(&c, "library_pins"), db::MAX_PINS as i64);
    }
}
