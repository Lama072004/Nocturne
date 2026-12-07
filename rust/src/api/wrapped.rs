//! Jahresrückblick „Dein Jahr in Klang“ / „Your Year in Sound“ – die
//! Schnittstelle, die Dart sieht.
//!
//! Die Rechnung selbst steht in `core::wrapped` (dort auch alle Regeln und
//! Tests). Hier liegen nur die Datentypen für Dart und die dünnen
//! Einstiegsfunktionen.
//!
//! Festgelegte Regeln (Nutzer):
//!  - Zeitraum 1. Januar 00:00 bis 15. Dezember 23:59:59 Ortszeit. Danach
//!    steht der Rückblick fest und wird gespeichert; vorher zeigt er den
//!    Stand vom 1. Januar bis zum Aufruf.
//!  - Ein Titel zählt ab mehr als 30 Sekunden Hörzeit.
//!  - Es zählt nur, was in Nocturne gehört wurde (lokaler Verlauf).
//!
//! WARUM die Zeitzone als Liste von Versätzen statt eines Werts?
//! Ein einziger Versatz (z. B. der heutige im Dezember, +60 min) läge für
//! alle Sommer-Wiedergaben eine Stunde daneben: Ein Titel um 0:30 Uhr im
//! Juli fiele auf den Vortag, die „Nachteule“ würde falsch gezählt. Dart
//! kennt die Sommerzeit-Umstellungen des Geräts und schickt jeden Wechsel
//! mit. Ein Eintrag allein = fester Versatz (so rechnen auch die Tests).
//!
//! `Serialize`/`Deserialize`: Ein fertiger Rückblick wird als JSON in der
//! Tabelle `year_reviews` gespeichert und später unverändert wieder gezeigt.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::api::models::Track;
use crate::core::{db, wrapped};

/// Ab `from_utc` (Unix-Sekunden) gilt `offset_minutes` (Ortszeit − UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TzOffset {
    pub from_utc: i64,
    pub offset_minutes: i32,
}

/// Ein Eintrag einer Bestenliste (Künstler, Album, Genre).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WrappedEntry {
    /// Interner Gruppierschlüssel (klein geschrieben bzw. ID). Stabil, damit
    /// die Oberfläche Einträge wiedererkennt (z. B. für Animationen).
    pub key: String,
    /// Server-ID (Künstler/Album), wenn bekannt – zum Öffnen der Seite.
    pub id: Option<String>,
    pub name: String,
    /// Bei Alben der Künstler.
    pub subtitle: Option<String>,
    pub cover_art_id: Option<String>,
    pub plays: u32,
    pub secs: u64,
}

/// Ein Titel der Top-Liste, vollständig, damit er direkt abspielbar ist
/// (Top-100-Playlist) – auch wenn der Rückblick aus dem Speicher kommt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WrappedTrack {
    pub track: Track,
    pub plays: u32,
    pub secs: u64,
}

/// Ein Kalendertag in Ortszeit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayStat {
    /// "JJJJ-MM-TT"
    pub day: String,
    pub plays: u32,
    pub secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonthStat {
    /// 1 = Januar … 12 = Dezember
    pub month: u32,
    pub plays: u32,
    pub secs: u64,
}

/// Die Top-5-Künstler eines Monats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonthArtists {
    pub month: u32,
    pub artists: Vec<WrappedEntry>,
}

/// Längste Folge von Tagen, an denen jeweils mindestens ein Titel lief.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Streak {
    pub days: u32,
    /// "JJJJ-MM-TT"
    pub first_day: String,
    pub last_day: String,
}

/// „Hör-Alter“: Wie alt wäre jemand, der mit dieser Musik groß geworden ist?
/// Regel siehe `core::wrapped::listening_age`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListeningAge {
    pub age: u32,
    /// Mittleres Erscheinungsjahr (Median über alle Wiedergaben).
    pub median_year: i32,
    /// Meistgehörtes Jahrzehnt, z. B. 1990.
    pub top_decade: i32,
    /// Auf wie vielen Wiedergaben (mit bekanntem Jahr) das beruht.
    pub plays_with_year: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListenerKind {
    /// Viel zwischen 22 und 5 Uhr gehört.
    NightOwl,
    /// Viel in Album-Sitzungen (mehrere Titel eines Albums am Stück).
    AlbumListener,
    /// Fast jeder Titel neu: viele verschiedene Titel.
    Explorer,
    /// Lieblingstitel immer wieder.
    Repeater,
    /// Keine Regel greift deutlich.
    AllRounder,
}

/// Hörertyp mit den Kennzahlen, aus denen er bestimmt wurde (für den Text
/// auf der Karte, z. B. „38 % deiner Titel nach 22 Uhr“).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListenerProfile {
    pub kind: ListenerKind,
    /// Anteil 0..1 der Wiedergaben zwischen 22:00 und 4:59 Uhr.
    pub night_share: f64,
    /// Anteil 0..1 der Wiedergaben in Album-Sitzungen.
    pub album_share: f64,
    /// Verschiedene Titel ÷ Wiedergaben (0..1).
    pub unique_share: f64,
    /// Wiedergaben je verschiedenem Titel (≥ 1).
    pub plays_per_track: f64,
}

/// Radio-Karte. Nur vorhanden, wenn im Zeitraum Radio gehört wurde.
/// Radio-Zeit zählt NICHT in die Musik-Minuten und Top-Listen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadioSummary {
    pub top_station_id: String,
    pub top_station_name: String,
    pub top_station_secs: u64,
    pub total_secs: u64,
    pub stations: u32,
}

/// Der ganze Rückblick eines Jahres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct YearInSound {
    pub year: i32,
    /// Zeitraum in UTC-Sekunden; `period_end` ist exklusiv.
    pub period_start: i64,
    pub period_end: i64,
    /// Letzter gezählter Tag in Ortszeit ("JJJJ-MM-TT"); leer, wenn der
    /// Zeitraum noch nicht begonnen hat.
    pub period_last_day: String,
    /// Anzahl Kalendertage im Zeitraum (bis heute bzw. bis 15.12.).
    pub period_days: u32,
    /// `true` = nach dem Stichtag, steht fest (und ist gespeichert).
    pub is_final: bool,
    pub generated_at: i64,

    /// Reicht der Verlauf für einen ehrlichen Rückblick? Sonst zeigt die
    /// Oberfläche nur die Zahlen und einen Hinweis.
    pub enough_data: bool,
    pub min_plays: u32,
    pub min_days: u32,

    pub total_plays: u32,
    pub total_secs: u64,
    pub listening_days: u32,
    pub distinct_tracks: u32,
    pub distinct_artists: u32,

    pub top_day: Option<DayStat>,
    pub top_month: Option<MonthStat>,
    /// Immer 12 Einträge (Januar bis Dezember).
    pub months: Vec<MonthStat>,
    /// Wiedergaben je Tagesstunde (Ortszeit), immer 24 Einträge.
    pub hours: Vec<u32>,

    /// Bis zu 100 Titel, meistgehörter zuerst.
    pub top_tracks: Vec<WrappedTrack>,
    pub top_artists: Vec<WrappedEntry>,
    pub top_albums: Vec<WrappedEntry>,
    pub top_genres: Vec<WrappedEntry>,
    /// Nur Monate mit Wiedergaben.
    pub monthly_artists: Vec<MonthArtists>,

    /// Künstler, die vor diesem Zeitraum nie in Nocturne liefen.
    pub new_artists_count: u32,
    pub new_artists: Vec<WrappedEntry>,
    /// Gab es VOR dem Zeitraum schon Verlauf? Wenn nicht, ist „neu entdeckt“
    /// nur „zum ersten Mal in Nocturne“ – die Oberfläche sagt das ehrlich.
    pub history_before: bool,

    pub longest_streak: Option<Streak>,
    pub listening_age: Option<ListeningAge>,
    pub listener: Option<ListenerProfile>,
    pub radio: Option<RadioSummary>,
}

/// Rückblick für `year`. Ein gespeicherter (fester) Rückblick wird
/// unverändert geliefert; sonst wird gerechnet und – nach dem Stichtag –
/// gespeichert.
pub fn year_in_sound(year: i32, tz: Vec<TzOffset>) -> Result<YearInSound> {
    wrapped::year_in_sound(year, &wrapped::Tz::new(&tz), db::now_secs())
}

/// Jahre, für die es einen Rückblick gibt (gespeichert oder mit Verlauf im
/// Zeitraum), neuestes zuerst. Das laufende Jahr ist immer dabei.
pub fn year_in_sound_years(tz: Vec<TzOffset>) -> Result<Vec<i32>> {
    wrapped::available_years(&wrapped::Tz::new(&tz), db::now_secs())
}

/// NUR FÜR TESTS IM EMULATOR (die Oberfläche zeigt den Knopf nur im
/// Debug-Build): erzeugt `months` Monate Verlauf bis heute, dazu etwas
/// Radio. Nimmt Titel aus der lokalen Bibliothekskopie, damit die
/// Top-100-Playlist echt abspielbar ist; ohne Kopie erfundene Titel.
/// Liefert die Zahl der geschriebenen Zeilen.
pub fn debug_seed_year_in_sound(months: u32, tz: Vec<TzOffset>) -> Result<u32> {
    wrapped::seed_test_data(months, &wrapped::Tz::new(&tz), db::now_secs())
}

/// Entfernt die mit [`debug_seed_year_in_sound`] erzeugten Daten wieder.
pub fn debug_clear_year_in_sound() -> Result<u32> {
    db::clear_test_listening()
}
