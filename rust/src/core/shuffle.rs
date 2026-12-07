//! Besseres Shuffle (Roadmap Punkt 10).
//!
//! Reines Zufallsmischen fühlt sich oft „unzufällig“ an: Drei Titel desselben
//! Künstlers hintereinander, oder genau das Lied, das man gestern schon
//! zweimal gehört hat, kommt als Erstes. Diese Datei mischt deshalb nach
//! Regeln, die sich mit festem Zufall (`StdRng::seed_from_u64`) vollständig
//! testen lassen:
//!
//!  1. **Jeder Titel einmal, bevor sich etwas wiederholt.** Das Ergebnis ist
//!     immer eine Umordnung (Permutation) der Eingabe. Kommt derselbe Titel
//!     mehrfach vor (Playlist mit Doppelten), steht jede ZWEITE Nennung erst
//!     hinter allen ersten Nennungen („Runden“).
//!  2. **Kürzlich Gehörtes kommt später.** Jeder Titel bekommt eine zufällige
//!     Wartezeit; je kürzer seine letzte Wiedergabe her ist, desto länger
//!     wartet er im Mittel (gewichtetes Mischen nach Efraimidis–Spirakis).
//!     Er fällt NICHT heraus – er kommt nur seltener früh dran.
//!  3. **Nicht derselbe Künstler, nicht dasselbe Album direkt hintereinander**,
//!     soweit die Auswahl das zulässt. Ein Durchgang über die gemischte Folge
//!     nimmt jeweils den frühesten Titel, der zum Vorgänger passt – und prüft
//!     dabei, dass für den Rest noch eine Lösung möglich bleibt (sonst stünden
//!     am Ende alle Titel des häufigsten Künstlers am Stück).
//!
//! Die eigene Warteschlange („Zur Warteschlange“) wird hier NIE angefasst:
//! `core::queue` gibt nur den Kontext (Album/Playlist) herein.
//!
//! WARUM in Rust und als reine Funktion? Dieselbe Regel gilt für die
//! Oberfläche und für den Wiedergabe-Dienst ohne Oberfläche (Runde neu mischen
//! bei „Alle wiederholen“). Und nur mit festem Zufall ist „kommt später“
//! überhaupt prüfbar.

use std::collections::HashMap;

use rand::Rng;

use crate::api::models::Track;
use crate::core::db;

/// So weit zurück zählt eine Wiedergabe als „kürzlich“. Älteres gilt als
/// nicht gehört (Gewicht 1).
pub const RECENT_WINDOW_SECS: i64 = 14 * 86_400;

/// Wie viele Kandidaten der Verteil-Durchgang je Platz höchstens prüft.
/// WARUM eine Grenze? Bei großen Playlists (10 000 Titel) bliebe das sonst im
/// ungünstigen Fall quadratisch. 256 reicht praktisch immer, um einen
/// passenden Titel zu finden; sonst greift die nächstschlechtere Wahl.
const SCAN_LIMIT: usize = 256;

/// Gewicht eines Titels für das Mischen: 1 = normal, kleiner = kommt im
/// Mittel später. Die Stufen sind bewusst grob (ein paar Stunden, ein Tag,
/// drei Tage, zwei Wochen) – feiner kann das niemand heraushören.
pub fn recency_weight(last_played: Option<i64>, now: i64) -> f64 {
    let Some(at) = last_played else { return 1.0 };
    let age = (now - at).max(0);
    if age < 6 * 3_600 {
        0.05
    } else if age < 86_400 {
        0.12
    } else if age < 3 * 86_400 {
        0.3
    } else if age < RECENT_WINDOW_SECS {
        0.6
    } else {
        1.0
    }
}

/// Vergleichsschlüssel für Künstler/Album: klein geschrieben und ohne
/// Leerraum am Rand. `None` = unbekannt, dann gibt es keine Einschränkung.
fn key(s: Option<&str>) -> Option<String> {
    s.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty())
}

/// Was der Verteil-Durchgang über einen Titel wissen muss.
#[derive(Debug, Clone)]
struct Item {
    id: String,
    artist: Option<String>,
    album: Option<String>,
}

impl Item {
    fn of(t: &Track) -> Self {
        Self {
            id: t.id.clone(),
            artist: key(t.artist.as_deref()),
            // Album-ID, sonst der Name: Zwei Alben namens „Greatest Hits“
            // verschiedener Künstler sind verschiedene Alben.
            album: t.album_id.clone().or_else(|| key(t.album.as_deref())),
        }
    }
}

/// Gleich im Sinne von „darf nicht direkt hintereinander“: Beide bekannt und
/// gleich. Unbekannt ist nie gleich (sonst klebten alle Titel ohne Angabe fest).
fn same(a: &Option<String>, b: &Option<String>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x == y)
}

/// Mischt `tracks` und gibt die neue Reihenfolge als Indizes zurück.
///
/// * `last_played`: Song-ID -> letzte Wiedergabe (Unix-Sekunden), nur für
///   kürzlich gehörte Titel nötig.
/// * `prev`: der Titel direkt davor (läuft gerade bzw. lief zuletzt). Der
///   erste gemischte Titel soll nicht vom selben Künstler/Album sein und nicht
///   derselbe Titel.
pub fn shuffle_order<R: Rng + ?Sized>(
    tracks: &[&Track],
    last_played: &HashMap<String, i64>,
    prev: Option<&Track>,
    now: i64,
    rng: &mut R,
) -> Vec<usize> {
    let items: Vec<Item> = tracks.iter().map(|t| Item::of(t)).collect();

    // Runde je Titel: erste Nennung = 0, zweite = 1 …
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let rounds: Vec<usize> = items
        .iter()
        .map(|it| {
            let n = seen.entry(it.id.as_str()).or_insert(0);
            *n += 1;
            *n - 1
        })
        .collect();

    // Zufällige Wartezeit je Titel: Exponentialverteilung mit Rate = Gewicht.
    // Kleines Gewicht -> lange Wartezeit -> im Mittel weiter hinten. Die
    // Reihenfolge der Zufallszahlen hängt nur von der Eingabe ab (deterministisch
    // bei festem Seed).
    let waits: Vec<f64> = tracks
        .iter()
        .map(|t| {
            let w = recency_weight(last_played.get(&t.id).copied(), now);
            // `gen::<f64>()` liefert [0, 1); 1 - u liegt in (0, 1], ln ist endlich.
            let u: f64 = 1.0 - rng.gen::<f64>();
            -u.ln() / w
        })
        .collect();

    let max_round = rounds.iter().copied().max().unwrap_or(0);
    let mut out = Vec::with_capacity(items.len());
    let mut prev_item = prev.map(Item::of);
    for round in 0..=max_round {
        let mut order: Vec<usize> = (0..items.len()).filter(|&i| rounds[i] == round).collect();
        // Stabil sortieren; Gleichstände (praktisch nie) nach Eingabeposition.
        order.sort_by(|&a, &b| waits[a].total_cmp(&waits[b]).then(a.cmp(&b)));
        let spread = spread(&order, &items, prev_item.as_ref());
        if let Some(&last) = spread.last() {
            prev_item = Some(items[last].clone());
        }
        out.extend(spread);
    }
    out
}

/// Wie oft jeder Wert (Künstler bzw. Album) in einer Runde noch übrig ist,
/// plus `freq[c]` = wie viele Werte genau c-mal übrig sind. Damit ist der
/// häufigste Wert bekannt, ohne alle Werte zu durchsuchen.
struct Counts<'a> {
    left: HashMap<&'a str, usize>,
    freq: Vec<usize>,
    max_c: usize,
}

impl<'a> Counts<'a> {
    fn new(keys: impl Iterator<Item = Option<&'a str>>, n: usize) -> Self {
        let mut left: HashMap<&str, usize> = HashMap::new();
        for k in keys.flatten() {
            *left.entry(k).or_insert(0) += 1;
        }
        let mut freq = vec![0usize; n + 2];
        for &c in left.values() {
            freq[c] += 1;
        }
        let max_c = left.values().copied().max().unwrap_or(0);
        Self { left, freq, max_c }
    }

    fn left(&self, key: Option<&str>) -> usize {
        key.and_then(|k| self.left.get(k).copied()).unwrap_or(0)
    }

    /// Bleibt der Rest ohne gleiche Nachbarn lösbar, wenn wir jetzt einen
    /// Titel mit `key` nehmen? Bedingung für den Rest mit `after` Plätzen,
    /// dessen erster Platz nicht wieder `key` sein darf: jeder andere Wert
    /// höchstens ⌈after/2⌉-mal, `key` selbst höchstens ⌊after/2⌋-mal.
    /// (Notwendig und hinreichend für EINE Eigenschaft; Künstler und Album
    /// werden je für sich geprüft – das reicht praktisch immer.)
    fn feasible(&self, key: Option<&str>, after: usize) -> bool {
        // Unbekannt: Für den Rest gilt keine Sperre am ersten Platz.
        let Some(k) = key else { return self.max_c <= after.div_ceil(2) };
        let c = self.left(Some(k));
        let others_max =
            if c == self.max_c && self.freq[self.max_c] == 1 { self.max_c.saturating_sub(1) } else { self.max_c };
        others_max <= after.div_ceil(2) && c.saturating_sub(1) <= after / 2
    }

    fn take(&mut self, key: Option<&str>) {
        let Some(c) = key.and_then(|k| self.left.get_mut(k)) else { return };
        self.freq[*c] -= 1;
        *c -= 1;
        self.freq[*c] += 1;
        while self.max_c > 0 && self.freq[self.max_c] == 0 {
            self.max_c -= 1;
        }
    }
}

/// Verteil-Durchgang einer Runde: Nimmt nacheinander den frühesten Titel
/// aus `order`, der zum Vorgänger passt. Bevorzugt (in dieser Folge):
///  1. anderer Künstler, anderes Album, anderer Titel UND der Rest bleibt
///     lösbar (der früheste solche Titel – so bleibt die Zufallsfolge samt
///     „kürzlich Gehörtes später“ weitgehend erhalten),
///  2. ist das unmöglich: anderer Künstler und anderes Album, und zwar vom
///     Künstler mit den MEISTEN übrigen Titeln. WARUM? „Häufigstes zuerst“
///     ergibt nachweislich die wenigsten Wiederholungen am Stück; nähme man
///     den frühesten, blieben am Ende mehr Titel desselben Künstlers übrig,
///     die dann aneinanderkleben.
///  3. wenigstens anderes Album und anderer Titel,
///  4. einfach der nächste.
fn spread(order: &[usize], items: &[Item], prev: Option<&Item>) -> Vec<usize> {
    let n = order.len();
    let mut taken = vec![false; n];
    let mut out = Vec::with_capacity(n);

    let mut artists = Counts::new(order.iter().map(|&i| items[i].artist.as_deref()), n);
    let mut albums = Counts::new(order.iter().map(|&i| items[i].album.as_deref()), n);

    let mut prev: Option<Item> = prev.cloned();
    let mut head = 0;
    for step in 0..n {
        while taken[head] {
            head += 1;
        }
        let after = n - step - 1;

        let differs = |i: usize, artist: bool, album: bool| -> bool {
            let Some(p) = prev.as_ref() else { return true };
            let it = &items[i];
            (!artist || !same(&it.artist, &p.artist)) && (!album || !same(&it.album, &p.album)) && it.id != p.id
        };

        let mut first_fit: Option<usize> = None;
        // (Position, übrige Titel des Künstlers, übrige des Albums)
        let mut most: Option<(usize, usize, usize)> = None;
        let mut album_only: Option<usize> = None;
        let mut scanned = 0;
        let mut pos = head;
        while pos < n && scanned < SCAN_LIMIT {
            if !taken[pos] {
                scanned += 1;
                let it = &items[order[pos]];
                if differs(order[pos], true, true) {
                    if artists.feasible(it.artist.as_deref(), after) && albums.feasible(it.album.as_deref(), after) {
                        first_fit = Some(pos);
                        break; // Besser geht es nicht.
                    }
                    let score = (artists.left(it.artist.as_deref()), albums.left(it.album.as_deref()));
                    if most.is_none_or(|(_, a, b)| score > (a, b)) {
                        most = Some((pos, score.0, score.1));
                    }
                } else if differs(order[pos], false, true) {
                    album_only.get_or_insert(pos);
                }
            }
            pos += 1;
        }
        let pick = first_fit.or(most.map(|m| m.0)).or(album_only).unwrap_or(head);

        taken[pick] = true;
        let i = order[pick];
        artists.take(items[i].artist.as_deref());
        albums.take(items[i].album.as_deref());
        prev = Some(items[i].clone());
        out.push(i);
    }
    out
}

/// Letzte Wiedergabe je Titel aus dem eigenen Verlauf, nur innerhalb von
/// [`RECENT_WINDOW_SECS`]. Ist die Datenbank nicht offen (Tests) oder
/// fehlerhaft, wird ohne Verlauf gemischt – Shuffle soll nie scheitern.
pub fn recent_snapshot(now: i64) -> HashMap<String, i64> {
    db::last_played_since(now - RECENT_WINDOW_SECS).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn t(id: &str, artist: &str, album: &str) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            artist: Some(artist.into()),
            album: Some(album.into()),
            album_id: Some(format!("al-{album}")),
            ..Default::default()
        }
    }

    fn run(tracks: &[Track], recent: &HashMap<String, i64>, prev: Option<&Track>, seed: u64) -> Vec<usize> {
        let refs: Vec<&Track> = tracks.iter().collect();
        shuffle_order(&refs, recent, prev, 1_000_000, &mut StdRng::seed_from_u64(seed))
    }

    /// Regel 1: immer eine Umordnung – jeder Titel genau einmal.
    #[test]
    fn result_is_a_permutation() {
        let tracks: Vec<Track> =
            (0..40).map(|i| t(&format!("t{i}"), &format!("a{}", i % 5), &format!("b{}", i % 8))).collect();
        for seed in 0..20 {
            let mut order = run(&tracks, &HashMap::new(), None, seed);
            order.sort_unstable();
            assert_eq!(order, (0..40).collect::<Vec<_>>());
        }
        assert!(run(&[], &HashMap::new(), None, 1).is_empty());
    }

    /// Gleicher Seed -> gleiche Folge (sonst wäre nichts davon testbar).
    #[test]
    fn same_seed_same_order() {
        let tracks: Vec<Track> = (0..30).map(|i| t(&format!("t{i}"), &format!("a{}", i % 4), "x")).collect();
        assert_eq!(run(&tracks, &HashMap::new(), None, 7), run(&tracks, &HashMap::new(), None, 7));
        assert_ne!(run(&tracks, &HashMap::new(), None, 7), run(&tracks, &HashMap::new(), None, 8));
    }

    /// Regel 1: Doppelte Titel kommen erst wieder, wenn alle anderen dran waren.
    #[test]
    fn duplicates_come_after_every_track_once() {
        let mut tracks: Vec<Track> = (0..10).map(|i| t(&format!("t{i}"), &format!("a{i}"), &format!("b{i}"))).collect();
        tracks.push(t("t3", "a3", "b3"));
        tracks.push(t("t7", "a7", "b7"));
        for seed in 0..30 {
            let order = run(&tracks, &HashMap::new(), None, seed);
            let ids: Vec<&str> = order.iter().map(|&i| tracks[i].id.as_str()).collect();
            let first_ten: std::collections::HashSet<&str> = ids[..10].iter().copied().collect();
            assert_eq!(first_ten.len(), 10, "erst jeder Titel einmal (Seed {seed}): {ids:?}");
        }
    }

    /// Regel 2: Kürzlich gehörte Titel stehen im Mittel deutlich weiter hinten.
    #[test]
    fn recently_played_tracks_come_later() {
        let tracks: Vec<Track> =
            (0..20).map(|i| t(&format!("t{i}"), &format!("a{i}"), &format!("b{i}"))).collect();
        // t0..t4 vor einer Stunde gehört.
        let recent: HashMap<String, i64> = (0..5).map(|i| (format!("t{i}"), 1_000_000 - 3_600)).collect();
        let (mut recent_pos, mut other_pos) = (0usize, 0usize);
        let mut recent_first = 0;
        for seed in 0..200 {
            let order = run(&tracks, &recent, None, seed);
            for (pos, &i) in order.iter().enumerate() {
                if i < 5 {
                    recent_pos += pos;
                } else {
                    other_pos += pos;
                }
            }
            if order[0] < 5 {
                recent_first += 1;
            }
        }
        let recent_avg = recent_pos as f64 / (200.0 * 5.0);
        let other_avg = other_pos as f64 / (200.0 * 15.0);
        assert!(recent_avg > 14.0, "kürzlich Gehörtes im Mittel hinten: {recent_avg}");
        assert!(other_avg < 8.0, "{other_avg}");
        // Ohne Gewichtung stünde in 25 % der Fälle ein kürzlich gehörter vorn.
        assert!(recent_first < 10, "nur selten ganz vorn: {recent_first} von 200");
        // Älter als das Fenster zählt nicht mehr.
        assert_eq!(recency_weight(Some(1_000_000 - RECENT_WINDOW_SECS - 1), 1_000_000), 1.0);
        assert!(recency_weight(Some(999_000), 1_000_000) < recency_weight(Some(1_000_000 - 2 * 86_400), 1_000_000));
    }

    fn adjacent_same_artist(order: &[usize], tracks: &[Track]) -> usize {
        order.windows(2).filter(|w| tracks[w[0]].artist == tracks[w[1]].artist).count()
    }

    /// Regel 3: Wo es möglich ist, nie derselbe Künstler direkt hintereinander.
    #[test]
    fn same_artist_never_back_to_back_when_avoidable() {
        // 4 Künstler à 5 Titel: lässt sich immer vermeiden.
        let tracks: Vec<Track> =
            (0..20).map(|i| t(&format!("t{i}"), &format!("a{}", i % 4), &format!("b{i}"))).collect();
        for seed in 0..100 {
            let order = run(&tracks, &HashMap::new(), None, seed);
            assert_eq!(adjacent_same_artist(&order, &tracks), 0, "Seed {seed}");
        }
        // Knapp lösbar: A A A B B -> nur A B A B A geht.
        let tight = vec![t("1", "A", "x1"), t("2", "A", "x2"), t("3", "A", "x3"), t("4", "B", "y1"), t("5", "B", "y2")];
        for seed in 0..50 {
            let order = run(&tight, &HashMap::new(), None, seed);
            assert_eq!(adjacent_same_artist(&order, &tight), 0, "Seed {seed}");
            assert_eq!(tight[order[0]].artist.as_deref(), Some("A"));
        }
    }

    /// Nicht lösbar (fast nur ein Künstler): so wenig Wiederholungen wie möglich,
    /// und trotzdem jeder Titel genau einmal.
    #[test]
    fn unavoidable_repeats_are_minimal() {
        let mut tracks: Vec<Track> = (0..8).map(|i| t(&format!("a{i}"), "A", &format!("x{i}"))).collect();
        tracks.push(t("b0", "B", "y0"));
        tracks.push(t("b1", "B", "y1"));
        for seed in 0..30 {
            let order = run(&tracks, &HashMap::new(), None, seed);
            assert_eq!(order.len(), 10);
            // 8 × A und 2 × B: Mindestens 5 Nachbarschaften A–A sind unvermeidbar.
            assert!(adjacent_same_artist(&order, &tracks) <= 5, "Seed {seed}: {order:?}");
        }
    }

    /// Regel 3 auch für Alben (Sampler: verschiedene Künstler, ein Album) und
    /// für den Übergang vom laufenden Titel zum ersten gemischten.
    #[test]
    fn same_album_and_previous_track_are_respected() {
        let tracks: Vec<Track> = vec![
            t("1", "A", "Mix"),
            t("2", "B", "Mix"),
            t("3", "C", "Mix"),
            t("4", "D", "Solo1"),
            t("5", "E", "Solo2"),
            t("6", "F", "Solo3"),
        ];
        let prev = t("0", "A", "Andere");
        for seed in 0..60 {
            let order = run(&tracks, &HashMap::new(), Some(&prev), seed);
            let albums = order.windows(2).filter(|w| tracks[w[0]].album_id == tracks[w[1]].album_id).count();
            assert_eq!(albums, 0, "Seed {seed}");
            assert_ne!(tracks[order[0]].artist.as_deref(), Some("A"), "nicht derselbe Künstler wie davor");
        }
    }

    /// Titel ohne Künstler/Album schränken nichts ein (und brechen nichts).
    #[test]
    fn unknown_artist_and_album_are_free() {
        let tracks: Vec<Track> =
            (0..6).map(|i| Track { id: format!("u{i}"), title: "x".into(), ..Default::default() }).collect();
        let mut order = run(&tracks, &HashMap::new(), None, 3);
        order.sort_unstable();
        assert_eq!(order, (0..6).collect::<Vec<_>>());
    }
}
