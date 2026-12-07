//! Wachstum der Bibliothek (Roadmap Punkt 6): Wie viele Titel, Alben bzw.
//! Künstler lagen zu jedem Zeitpunkt auf dem Server?
//!
//! Quelle ist das Hinzugefügt-Datum, das der SERVER je Titel liefert und das
//! in der lokalen Bibliothekskopie (`library`) steht (`Track::added_at`):
//!  - Subsonic/Navidrome: `created` des Titels,
//!  - Jellyfin/Emby: `DateCreated` (wird mit `Fields` angefordert),
//!  - Plex: `addedAt`.
//! Damit ist die Kurve auch rückwirkend gefüllt und offline verfügbar.
//!
//! Ein Album bzw. Künstler zählt ab dem FRÜHESTEN Hinzufügen eines seiner
//! Titel – so lange gibt es ihn in der Sammlung.
//!
//! Grenzen (ehrlich, steht auch in der Oberfläche): Gelöschte Musik fehlt
//! rückwirkend (sie ist nicht mehr in der Kopie), und nach einem Neuaufbau
//! des Servers beginnen die Daten neu. Titel ohne Datum zählen zur Gesamtzahl,
//! aber nicht zur Kurve (`undated`).
//!
//! Gerechnet wird erst, wenn die Oberfläche den Bereich aufklappt – eine
//! Sortierung über alle Titel, nichts im Hintergrund.

use std::collections::HashMap;

use crate::api::local::{GrowthKind, GrowthPoint, GrowthRange, GrowthSeries};
use crate::api::models::Track;

const DAY: i64 = 86_400;

/// So viele Stützstellen hat die Kurve höchstens. Mehr sieht man auf einem
/// Handy-Bildschirm nicht, und die Brücke zu Dart bleibt klein.
pub const MAX_POINTS: usize = 120;

/// Hinzugefügt-Zeitpunkte der gewählten Art (sortiert) und die Zahl der
/// Einträge ohne Datum.
pub fn added_dates(tracks: &[Track], kind: GrowthKind) -> (Vec<i64>, u32) {
    // Ein Datum <= 0 ist kein Datum (manche Server liefern 0 für „unbekannt“).
    let date = |t: &Track| t.added_at.filter(|a| *a > 0);
    let mut dates: Vec<i64> = Vec::new();
    let mut undated = 0u32;
    match kind {
        GrowthKind::Tracks => {
            for t in tracks {
                match date(t) {
                    Some(d) => dates.push(d),
                    None => undated += 1,
                }
            }
        }
        GrowthKind::Albums | GrowthKind::Artists => {
            // Gruppenschlüssel -> frühestes Datum (None = noch keins gesehen).
            let mut first: HashMap<String, Option<i64>> = HashMap::new();
            for t in tracks {
                let key = match kind {
                    GrowthKind::Albums => t
                        .album_id
                        .clone()
                        .or_else(|| t.album.as_deref().map(|a| format!("name:{}", a.trim().to_lowercase()))),
                    _ => t
                        .artist_id
                        .clone()
                        .or_else(|| t.artist.as_deref().map(|a| format!("name:{}", a.trim().to_lowercase()))),
                };
                let Some(key) = key.filter(|k| !k.is_empty() && k != "name:") else { continue };
                let slot = first.entry(key).or_insert(None);
                if let Some(d) = date(t) {
                    *slot = Some(slot.map_or(d, |old| old.min(d)));
                }
            }
            for d in first.into_values() {
                match d {
                    Some(d) => dates.push(d),
                    None => undated += 1,
                }
            }
        }
    }
    dates.sort_unstable();
    (dates, undated)
}

/// Baut die Kurve: Gesamtzahl (mit Datum) zu gleichmäßig verteilten
/// Zeitpunkten bis `now`.
///
/// * `Year`: die letzten 365 Tage, Startwert = alles davor (die Kurve beginnt
///   also nicht bei null, sondern beim Stand vor einem Jahr).
/// * `All`: vom ersten Hinzufügen bis heute.
///
/// Leer (`points` leer), wenn es kein einziges Datum gibt.
pub fn series(dates: &[i64], undated: u32, range: GrowthRange, now: i64) -> GrowthSeries {
    let total = dates.len() as u32 + undated;
    let Some(&first) = dates.first() else {
        return GrowthSeries { points: Vec::new(), total, undated };
    };
    let start = match range {
        GrowthRange::Year => now - 365 * DAY,
        // Mindestens ein Tag Spanne, sonst wäre die Kurve ein einzelner Punkt.
        GrowthRange::All => first.min(now - DAY),
    };
    let span = (now - start).max(1);
    // Ein Punkt je Tag, höchstens MAX_POINTS.
    let steps = ((span / DAY) as usize).clamp(1, MAX_POINTS - 1);
    let count_until = |t: i64| dates.partition_point(|&d| d <= t) as u32;
    let mut points: Vec<GrowthPoint> = (0..=steps)
        .map(|i| {
            let at = start + (span as i128 * i as i128 / steps as i128) as i64;
            GrowthPoint { at_secs: at, total: count_until(at) }
        })
        .collect();
    // Einträge mit Datum in der Zukunft (falsch gehende Server-Uhr) zählen
    // im letzten Punkt mit: Sie SIND schon in der Sammlung.
    if let Some(last) = points.last_mut() {
        last.total = dates.len() as u32;
    }
    GrowthSeries { points, total, undated }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn t(id: &str, album: &str, artist: &str, added_days_ago: Option<i64>) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            album: Some(album.into()),
            album_id: Some(format!("al-{album}")),
            artist: Some(artist.into()),
            artist_id: Some(format!("ar-{artist}")),
            added_at: added_days_ago.map(|d| NOW - d * DAY),
            ..Default::default()
        }
    }

    fn lib() -> Vec<Track> {
        vec![
            t("1", "A", "X", Some(1000)),
            t("2", "A", "X", Some(10)), // später nachgeliefert: Album zählt ab Tag 1000
            t("3", "B", "Y", Some(200)),
            t("4", "C", "Y", Some(30)),
            t("5", "D", "Z", None), // ohne Datum
        ]
    }

    #[test]
    fn dates_per_kind_use_the_earliest_track() {
        let (d, u) = added_dates(&lib(), GrowthKind::Tracks);
        assert_eq!((d.len(), u), (4, 1));
        assert!(d.windows(2).all(|w| w[0] <= w[1]), "sortiert");
        let (d, u) = added_dates(&lib(), GrowthKind::Albums);
        assert_eq!(d, [NOW - 1000 * DAY, NOW - 200 * DAY, NOW - 30 * DAY]);
        assert_eq!(u, 1, "Album D hat kein Datum");
        let (d, u) = added_dates(&lib(), GrowthKind::Artists);
        assert_eq!(d, [NOW - 1000 * DAY, NOW - 200 * DAY]);
        assert_eq!(u, 1);
        // Datum 0 gilt als unbekannt.
        let zero = vec![Track { id: "z".into(), added_at: Some(0), ..Default::default() }];
        assert_eq!(added_dates(&zero, GrowthKind::Tracks), (vec![], 1));
    }

    #[test]
    fn year_series_starts_at_the_old_total_and_ends_at_today() {
        let (d, u) = added_dates(&lib(), GrowthKind::Tracks);
        let s = series(&d, u, GrowthRange::Year, NOW);
        assert_eq!(s.total, 5);
        assert_eq!(s.undated, 1);
        assert!(s.points.len() <= MAX_POINTS);
        // Vor einem Jahr lag nur Titel 1 (vor 1000 Tagen) schon da.
        assert_eq!(s.points[0].total, 1);
        assert_eq!(s.points[0].at_secs, NOW - 365 * DAY);
        let last = s.points.last().unwrap();
        assert_eq!((last.at_secs, last.total), (NOW, 4));
        // Monoton steigend, Zeit aufsteigend.
        assert!(s.points.windows(2).all(|w| w[0].total <= w[1].total && w[0].at_secs < w[1].at_secs));
    }

    #[test]
    fn all_series_starts_at_the_first_addition() {
        let (d, u) = added_dates(&lib(), GrowthKind::Albums);
        let s = series(&d, u, GrowthRange::All, NOW);
        assert_eq!(s.points[0].at_secs, NOW - 1000 * DAY);
        assert_eq!(s.points[0].total, 1);
        assert_eq!(s.points.last().unwrap().total, 3);
        assert_eq!(s.points.len(), MAX_POINTS);
    }

    #[test]
    fn empty_and_future_dates() {
        // Leere Bibliothek oder nur Titel ohne Datum: keine Kurve.
        let s = series(&[], 3, GrowthRange::All, NOW);
        assert!(s.points.is_empty());
        assert_eq!(s.total, 3);
        // Datum in der Zukunft zählt im letzten Punkt mit.
        let s = series(&[NOW - DAY, NOW + 5 * DAY], 0, GrowthRange::Year, NOW);
        assert_eq!(s.points.last().unwrap().total, 2);
        // Nur heute Hinzugefügtes: trotzdem mindestens zwei Punkte.
        let s = series(&[NOW], 0, GrowthRange::All, NOW);
        assert!(s.points.len() >= 2);
    }
}
