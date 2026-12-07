//! „Lange nicht gehört“ (Roadmap Punkt 8): Alben, die früher oft gehört
//! wurden und seit Monaten nicht mehr.
//!
//! Quelle ist allein der EIGENE Hörverlauf der App (Tabelle `plays`), kein
//! Server-Mix. Die Regeln stehen hier als reine Funktion, damit sie ohne
//! Datenbank und mit festen Zeitpunkten testbar sind; `db::album_history`
//! liefert nur die Zahlen je Album.
//!
//! # Regeln
//!  - **Genug Verlauf:** Die erste Wiedergabe liegt mindestens
//!    [`MIN_HISTORY_DAYS`] zurück. Sonst kann noch nichts „lange her“ sein,
//!    und die Reihe bleibt ausgeblendet.
//!  - **Früher oft:** mindestens [`MIN_PLAYS`] Wiedergaben an mindestens
//!    [`MIN_DAYS`] verschiedenen Tagen. Ein einmal komplett durchgehörtes
//!    Album (12 Titel an einem Abend) ist noch kein Lieblingsalbum.
//!  - **Seit Monaten nicht:** letzte Wiedergabe älter als [`QUIET_DAYS`].
//!  - Reihenfolge: am meisten gehörte zuerst; bei Gleichstand das, dessen
//!    letzte Wiedergabe länger her ist.
//!  - Weniger als [`MIN_RESULTS`] Treffer: Reihe ausblenden (eine einzelne
//!    Kachel wirkt wie ein Fehler, nicht wie eine Empfehlung).

/// Mindestalter des Verlaufs in Tagen.
pub const MIN_HISTORY_DAYS: i64 = 120;
/// So viele Tage ohne Wiedergabe gelten als „lange nicht gehört“.
pub const QUIET_DAYS: i64 = 90;
/// Mindestzahl Wiedergaben eines Albums.
pub const MIN_PLAYS: u32 = 6;
/// An so vielen verschiedenen Tagen muss es gehört worden sein.
pub const MIN_DAYS: u32 = 2;
/// Weniger Treffer -> Reihe ausblenden.
pub const MIN_RESULTS: usize = 2;

const DAY: i64 = 86_400;

/// Hörverlauf eines Albums (aus `db::album_history`).
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumHistory {
    pub album_id: String,
    pub name: String,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub plays: u32,
    /// An wie vielen verschiedenen Tagen gehört.
    pub days: u32,
    /// Letzte Wiedergabe (Unix-Sekunden).
    pub last_played: i64,
}

/// Wählt die Alben für „Lange nicht gehört“ aus (höchstens `limit`).
/// `first_play`: erste Wiedergabe überhaupt; `None` = gar kein Verlauf.
pub fn pick(mut rows: Vec<AlbumHistory>, first_play: Option<i64>, now: i64, limit: usize) -> Vec<AlbumHistory> {
    let Some(first) = first_play else { return Vec::new() };
    if now - first < MIN_HISTORY_DAYS * DAY {
        return Vec::new();
    }
    rows.retain(|r| r.plays >= MIN_PLAYS && r.days >= MIN_DAYS && now - r.last_played >= QUIET_DAYS * DAY);
    if rows.len() < MIN_RESULTS {
        return Vec::new();
    }
    rows.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then(a.last_played.cmp(&b.last_played))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    rows.truncate(limit);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Track;
    use crate::core::db;

    const NOW: i64 = 1_800_000_000;

    fn row(id: &str, plays: u32, days: u32, days_ago: i64) -> AlbumHistory {
        AlbumHistory {
            album_id: id.into(),
            name: id.into(),
            artist: None,
            artist_id: None,
            cover_art_id: None,
            plays,
            days,
            last_played: NOW - days_ago * DAY,
        }
    }

    #[test]
    fn picks_often_played_albums_not_heard_for_months() {
        let rows = vec![
            row("oft_lange_her", 30, 10, 200),
            row("oft_kuerzlich", 40, 12, 10), // kürzlich gehört -> nein
            row("selten", 3, 3, 200),         // zu wenig Wiedergaben -> nein
            row("ein_abend", 12, 1, 200),     // nur an einem Tag -> nein
            row("auch_lange_her", 30, 5, 300),
            row("mittel", 8, 2, 95),
        ];
        let first = Some(NOW - 400 * DAY);
        let got: Vec<String> = pick(rows, first, NOW, 10).into_iter().map(|r| r.album_id).collect();
        // Gleich viele Wiedergaben: länger her zuerst.
        assert_eq!(got, ["auch_lange_her", "oft_lange_her", "mittel"]);
    }

    #[test]
    fn hidden_when_history_is_too_short_or_too_thin() {
        let rows = vec![row("a", 30, 10, 100), row("b", 30, 10, 100)];
        // Verlauf erst 100 Tage alt: zu kurz.
        assert!(pick(rows.clone(), Some(NOW - 100 * DAY), NOW, 10).is_empty());
        // Gar kein Verlauf.
        assert!(pick(rows.clone(), None, NOW, 10).is_empty());
        // Nur EIN Treffer: Reihe ausblenden.
        assert!(pick(vec![rows[0].clone()], Some(NOW - 400 * DAY), NOW, 10).is_empty());
        // Grenze beim Limit.
        assert_eq!(pick(rows, Some(NOW - 400 * DAY), NOW, 1).len(), 1);
    }

    /// Der ganze Weg über die Datenbank-Abfrage: nur gezählte Wiedergaben,
    /// Tage werden richtig gezählt, Alben ohne ID fallen heraus.
    #[test]
    fn database_history_feeds_the_rules() {
        let c = db::test_connection();
        let track = |id: &str, album: Option<&str>| Track {
            id: id.into(),
            title: id.into(),
            artist: Some("K".into()),
            album: album.map(|a| format!("Album {a}")),
            album_id: album.map(Into::into),
            ..Default::default()
        };
        let play = |t: &Track, at: i64, counted: bool| {
            c.execute(
                "INSERT INTO plays (track_id, title, artist, album, album_id, played_at, listened_secs, track_json, counted)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 200, '{}', ?7)",
                rusqlite::params![t.id, t.title, t.artist, t.album, t.album_id, at, counted],
            )
            .unwrap();
        };
        // Album x: 8 Wiedergaben an 4 Tagen, vor 200–203 Tagen.
        for i in 0..8 {
            play(&track(&format!("x{i}"), Some("x")), NOW - (200 + i % 4) * DAY, true);
        }
        // Album y: 6 gezählte + 5 ungezählte, an 2 Tagen, vor 150 Tagen.
        for i in 0..6 {
            play(&track("y", Some("y")), NOW - (150 + i % 2) * DAY, true);
        }
        for _ in 0..5 {
            play(&track("y", Some("y")), NOW - 10 * DAY, false); // zählt nicht
        }
        // Ohne Album-ID: nicht dabei.
        for i in 0..10 {
            play(&track("n", None), NOW - (300 + i) * DAY, true);
        }
        let (rows, first) = db::album_history_on(&c).unwrap();
        assert_eq!(first, Some(NOW - 309 * DAY));
        let x = rows.iter().find(|r| r.album_id == "x").unwrap();
        assert_eq!((x.plays, x.days, x.name.as_str()), (8, 4, "Album x"));
        let y = rows.iter().find(|r| r.album_id == "y").unwrap();
        assert_eq!((y.plays, y.days), (6, 2), "ungezählte Wiedergaben zählen nicht");
        assert_eq!(y.last_played, NOW - 150 * DAY);
        assert_eq!(rows.len(), 2);
        let got: Vec<String> = pick(rows, first, NOW, 12).into_iter().map(|r| r.album_id).collect();
        assert_eq!(got, ["x", "y"]);
    }
}
