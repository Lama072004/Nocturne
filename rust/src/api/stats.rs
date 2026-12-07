//! Hörverlauf, Statistik und Scrobbling.
//!
//! Ablauf, wenn ein Titel gehört wurde (`report_play`, nur vom
//! Wiedergabe-Dienst über JNI):
//!  1. In den lokalen Verlauf schreiben (Grundlage für Statistik und später
//!     Smart-Playlists). Das klappt immer, auch offline. Zeitpunkt ist das
//!     Titelende, das der Dienst mitschickt.
//!  2. In die Scrobble-Warteschlange legen.
//!  3. Versuchen, die Warteschlange an den Server zu schicken. Klappt das
//!     nicht (kein Netz), bleibt der Eintrag liegen und wird beim nächsten
//!     Mal nachgereicht – mit dem ursprünglichen Zeitpunkt.

use anyhow::Result;

use crate::api::library;
use crate::api::models::{Album, Track};
use crate::core::db::{self, TopBy};
use crate::core::runtime;

/// Meldet dem Server "läuft gerade". Rein informativ, Fehler sind egal.
pub fn report_now_playing(track_id: String) {
    if let Ok(c) = library::client() {
        let _ = runtime::block_on_net(c.scrobble(&track_id, None, false));
    }
}

/// Ein Titel wurde gehört (gemeldet vom Wiedergabe-Dienst über JNI).
///
/// * `listened_ms`: tatsächlich gehörte Zeit (ohne Pausen).
/// * `player_duration_ms`: Länge laut Player, 0 = unbekannt.
/// * `ended_at_ms`: Wanduhr-Zeit, zu der der Titel ENDETE (Unix-ms), 0 =
///   unbekannt.
///
/// Der Dienst meldet seit Schema v3 JEDE Wiedergabe über 30 s (für den
/// Jahresrückblick) und zusätzlich kürzere, die die Scrobble-Regel erfüllen
/// (z. B. ein 20-s-Titel, ganz gehört). Ob sie auch für Statistik und
/// Scrobbling zählt, entscheidet [`db::counts_as_scrobble_ms`]; nur dann
/// geht sie an den Server.
///
/// Bewusst `pub(crate)`: Nur der Dienst zählt Hörzeit (siehe
/// PlaybackService.kt, „Hörzeit“). Dart darf das nicht auch noch tun, sonst
/// stünde jeder Titel doppelt im Verlauf.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn report_play(
    track: Track,
    listened_ms: i64,
    player_duration_ms: i64,
    ended_at_ms: i64,
) -> Result<()> {
    let now = db::now_secs();
    let listened_ms = listened_ms.max(0) as u64;
    let duration_ms = effective_duration_ms(track.duration_secs, player_duration_ms);
    let counted = db::counts_as_scrobble_ms(listened_ms, duration_ms);
    // Erst NACH der Entscheidung auf Sekunden kürzen (siehe
    // counts_as_scrobble_ms). Abschneiden statt Runden: Der Rückblick
    // verlässt sich darauf, dass eine gespeicherte 30 „über 30 s“ heißt.
    let listened_secs = u32::try_from(listened_ms / 1000).unwrap_or(u32::MAX);
    let played_at = played_at_secs(ended_at_ms, now);
    db::record_play(&track, listened_secs, played_at, counted)?;
    if counted {
        db::add_pending_scrobble(&track.id, played_at * 1000)?;
        flush_scrobbles();
    }
    Ok(())
}

/// Länge für die Halbe-Länge-Regel in ms.
///
/// Vorrang hat die Länge des Servers (Metadaten, ganze Sekunden). Fehlt sie
/// oder ist sie 0 – das liefern manche Server für Streams ohne Tags –, gilt
/// die Länge, die der Player beim Abspielen ermittelt hat. Ohne beides:
/// unbekannt, dann zählt nur die 4-Minuten-Grenze.
///
/// WARUM nicht immer die Player-Länge? Bei umgewandelten Streams (Opus/MP3
/// vom Server) schätzt der Player die Länge manchmal nur; die Angabe aus
/// den Tags ist verlässlicher. (Review R-001: Vorher fiel die Player-Länge
/// ganz weg, und ein 3-Minuten-Titel ohne Serverlänge zählte nie.)
pub(crate) fn effective_duration_ms(server_secs: Option<u32>, player_ms: i64) -> Option<u64> {
    match server_secs {
        Some(s) if s > 0 => Some(u64::from(s) * 1000),
        _ => (player_ms > 0).then_some(player_ms as u64),
    }
}

/// Zeitpunkt der Wiedergabe für den Verlauf (Unix-Sekunden) = Titelende.
///
/// WARUM nicht einfach „jetzt“? Die Meldung wird im Hintergrund verarbeitet;
/// hängt der Netz-Thread an einem langsamen Server, vergehen leicht Sekunden.
/// Endet ein Titel am 15.12. um 23:59:58 und wird erst nach Mitternacht
/// verarbeitet, fiele er sonst aus dem Jahresrückblick (Stichtag).
///
/// Unplausible Werte (0, mehr als eine Minute in der Zukunft) ersetzen wir
/// durch „jetzt“ – eine falsch gehende Uhr soll keine Wiedergabe in ein
/// anderes Jahr schieben.
pub(crate) fn played_at_secs(ended_at_ms: i64, now_secs: i64) -> i64 {
    let ended = ended_at_ms.div_euclid(1000);
    if ended_at_ms <= 0 || ended > now_secs + 60 {
        now_secs
    } else {
        ended
    }
}

/// Schickt wartende Scrobbles an den Server, älteste zuerst.
///
/// Beim ersten Fehler wird abgebrochen: Ist der Server nicht erreichbar,
/// scheitern die restlichen auch, und jeder Versuch kostet Akku und Zeit.
pub fn flush_scrobbles() {
    // Nur EIN Nachreichen zur selben Zeit. Sonst könnten zwei gleichzeitige
    // Aufrufe (Titelende + Netzwechsel) dieselben wartenden Einträge lesen
    // und doppelt an den Server schicken. `try_lock`: Läuft schon eines,
    // ist nichts zu tun – es nimmt die neuen Einträge gleich mit.
    static FLUSHING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = FLUSHING.try_lock() else { return };
    let Ok(c) = library::client() else { return };
    let Ok(pending) = db::pending_scrobbles(50) else { return };
    for (row_id, track_id, time_ms) in pending {
        if runtime::block_on_net(c.scrobble(&track_id, Some(time_ms), true)).is_err() {
            break;
        }
        let _ = db::delete_pending_scrobble(row_id);
    }
}

/// Eine Zeile einer Bestenliste (Titel, Künstler oder Album).
#[derive(Debug, Clone)]
pub struct StatEntry {
    pub id: Option<String>,
    pub name: String,
    pub subtitle: Option<String>,
    pub cover_art_id: Option<String>,
    pub plays: u32,
    pub listened_secs: u32,
}

#[derive(Debug, Clone)]
pub struct DayCount {
    /// Kalendertag in Ortszeit, "JJJJ-MM-TT".
    pub day: String,
    pub plays: u32,
}

#[derive(Debug, Clone)]
pub struct ListeningStats {
    pub total_plays: u32,
    pub total_secs: u64,
    pub top_tracks: Vec<StatEntry>,
    pub top_artists: Vec<StatEntry>,
    pub top_albums: Vec<StatEntry>,
    /// Wiedergaben pro Tag (nur Tage mit mindestens einer Wiedergabe).
    pub days: Vec<DayCount>,
    /// Wiedergaben je Tagesstunde, immer 24 Einträge.
    pub hours: Vec<u32>,
}

fn entries(by: TopBy, since: i64) -> Result<Vec<StatEntry>> {
    Ok(db::top(by, since, 10)?
        .into_iter()
        .map(|r| StatEntry {
            id: r.id,
            name: r.name,
            subtitle: r.subtitle,
            cover_art_id: r.cover_art_id,
            plays: r.plays,
            listened_secs: r.listened_secs,
        })
        .collect())
}

/// Statistik über die letzten `days` Tage. `None` = gesamter Verlauf.
pub fn listening_stats(days: Option<u32>) -> Result<ListeningStats> {
    let since = days.map(|d| db::now_secs() - d as i64 * 86_400).unwrap_or(0);
    let (total_plays, total_secs) = db::totals(since)?;
    Ok(ListeningStats {
        total_plays,
        total_secs,
        top_tracks: entries(TopBy::Track, since)?,
        top_artists: entries(TopBy::Artist, since)?,
        top_albums: entries(TopBy::Album, since)?,
        days: db::plays_per_day(since)?
            .into_iter()
            .map(|(day, plays)| DayCount { day, plays })
            .collect(),
        hours: db::plays_per_hour(since)?,
    })
}

/// Ein Eintrag im Verlauf.
#[derive(Debug, Clone)]
pub struct PlayRecord {
    pub track: Track,
    pub played_at_ms: i64,
}

pub fn recent_plays(limit: u32) -> Result<Vec<PlayRecord>> {
    Ok(db::recent_plays(limit)?
        .into_iter()
        .map(|(track, at)| PlayRecord { track, played_at_ms: at * 1000 })
        .collect())
}

/// „Lange nicht gehört“ (Roadmap Punkt 8): Alben, die früher oft und seit
/// Monaten nicht mehr gehört wurden – allein aus dem eigenen Verlauf, ohne
/// Netz. Leer, solange der Verlauf dafür nicht reicht; die Startseite blendet
/// die Reihe dann aus. Regeln: siehe `core::forgotten`.
pub fn forgotten_albums(limit: u32) -> Result<Vec<Album>> {
    let (rows, first) = db::album_history()?;
    Ok(crate::core::forgotten::pick(rows, first, db::now_secs(), limit as usize)
        .into_iter()
        .map(|r| Album {
            id: r.album_id,
            name: r.name,
            artist: r.artist,
            artist_id: r.artist_id,
            cover_art_id: r.cover_art_id,
            ..Default::default()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::db::counts_as_scrobble;

    /// Regression R-001 / P-001: Ohne Serverlänge zählt die Player-Länge.
    #[test]
    fn player_length_fills_missing_server_length() {
        assert_eq!(effective_duration_ms(Some(200), 999_000), Some(200_000), "Server hat Vorrang");
        assert_eq!(effective_duration_ms(None, 180_500), Some(180_500));
        assert_eq!(effective_duration_ms(Some(0), 180_500), Some(180_500), "0 = unbekannt");
        assert_eq!(effective_duration_ms(None, 0), None);
        assert_eq!(effective_duration_ms(None, -1), None);
    }

    #[test]
    fn played_at_is_the_end_of_the_track() {
        // 15.12.2026 23:59:58 UTC – verarbeitet erst nach Mitternacht.
        let ended_ms = 1_797_379_198_000;
        let now = 1_797_379_205;
        assert_eq!(played_at_secs(ended_ms, now), 1_797_379_198);
        // Unbekannt oder unplausibel: jetzt.
        assert_eq!(played_at_secs(0, now), now);
        assert_eq!(played_at_secs((now + 3_600) * 1000, now), now);
    }

    /// Ganzer Weg wie vom Dienst: 3-Minuten-Titel ohne Serverlänge, etwas
    /// mehr als die Hälfte gehört -> zählt; Zeitpunkt = Titelende.
    #[test]
    fn report_play_counts_with_player_length_and_end_time() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        let track = Track { id: "t1".into(), title: "T".into(), ..Default::default() };
        let ended_ms = (db::now_secs() - 10) * 1000;
        report_play(track.clone(), 95_000, 180_000, ended_ms).unwrap();
        let recent = db::recent_plays(5).unwrap();
        assert_eq!(recent.len(), 1, "zählt jetzt für Statistik und Scrobbling");
        assert_eq!(recent[0].1, ended_ms / 1000, "played_at = Titelende");
        let pending = db::pending_scrobbles(5).unwrap();
        assert_eq!(pending[0].2, ended_ms, "Scrobble mit demselben Zeitpunkt");

        // Unter der Hälfte (80 s von 180 s), aber über 30 s: nur Rückblick.
        report_play(track, 80_000, 180_000, ended_ms).unwrap();
        assert_eq!(db::recent_plays(5).unwrap().len(), 1);
        assert_eq!(db::wrapped_plays(0, i64::MAX).unwrap().len(), 2);
    }

    /// Die bisherige Regel muss nach dem Umzug aus dem Dienst gleich bleiben.
    #[test]
    fn scrobble_rule_half_or_four_minutes() {
        // Hälfte erreicht / knapp verfehlt.
        assert!(counts_as_scrobble(100, Some(200)));
        assert!(!counts_as_scrobble(99, Some(200)));
        // Kurzer Titel ganz gehört: zählt, obwohl unter 30 s.
        assert!(counts_as_scrobble(20, Some(20)));
        // 4 Minuten reichen auch bei sehr langen Titeln.
        assert!(counts_as_scrobble(240, Some(3_600)));
        assert!(!counts_as_scrobble(239, Some(3_600)));
        // Länge unbekannt: nur die 4-Minuten-Grenze.
        assert!(!counts_as_scrobble(200, None));
        assert!(!counts_as_scrobble(200, Some(0)));
        assert!(counts_as_scrobble(240, None));
        // Nichts gehört zählt nie.
        assert!(!counts_as_scrobble(0, Some(0)));
    }
}
