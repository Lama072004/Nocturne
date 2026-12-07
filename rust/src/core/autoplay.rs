//! Autoplay und Radio: WELCHE Titel kommen, wenn die Warteschlange zu Ende
//! geht (Autoplay) oder ein Radio startet.
//!
//! Vorbild ist Feishin (`use-auto-dj.ts`, `auto-dj-songs.ts`), mit zwei
//! bewussten Abweichungen (siehe docs/ROADMAP.md, Punkt 2):
//!  - „Nur ähnliche“ liefert WIRKLICH nur ähnliche Titel. Findet der Server
//!    keine, kommt nichts (Feishin weicht dann doch auf Zufall aus).
//!  - Nicht bei „Wiederholen“: Dort geht die Warteschlange nie zu Ende.
//!
//! # Reihenfolge bei der Strategie „ähnlich“
//!  1. ähnliche Titel des Servers (in der Reihenfolge des Servers),
//!  2. gleiches Genre wie der Ausgangstitel,
//!  3. gleicher Album-Künstler,
//!  4. Zufall aus der Bibliothek.
//!
//! Stufen 2–4 kommen aus einem „Vorrat“ (`pool`): online die lokale Kopie
//! der Bibliothek, offline NUR die Downloads – so spielt Autoplay ohne Netz
//! nichts an, was gar nicht abspielbar wäre. Innerhalb einer Stufe wird
//! gemischt, damit nicht jedes Mal dieselben Titel kommen.
//!
//! WARUM eine reine Funktion ohne Netz und Datenbank? Die Regeln (Reihenfolge,
//! Doppelte, Wiederholen, offline) sind genau das, was schiefgehen kann und
//! sich im Emulator kaum prüfen lässt. Hier sind sie mit festem Zufall
//! (`StdRng::seed_from_u64`) vollständig testbar. Netz und Datenbank holt
//! `api::radio` und reicht nur die Listen herein.

use std::collections::HashSet;

use rand::seq::SliceRandom;
use rand::Rng;

use crate::api::models::{RepeatMode, Track};
use crate::api::settings::{AppSettings, AutoplayStrategy};

/// Höchstens so viele Titel je Auslösung (Einstellung wird darauf begrenzt).
pub const MAX_COUNT: u32 = 50;

/// Länge eines Radios (ohne den Ausgangstitel).
pub const RADIO_COUNT: usize = 20;

/// Woher ein Titel stammt. Die Oberfläche nennt das beim Radio beim Namen,
/// damit niemand „ähnlich“ glaubt, wo „gleiches Genre“ drin ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    ServerSimilar,
    SameGenre,
    SameAlbumArtist,
    Random,
}

/// Einstellungen für eine Zusammenstellung.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub count: usize,
    pub whole_albums: bool,
    pub strategy: AutoplayStrategy,
    pub allow_duplicates: bool,
    pub only_similar: bool,
}

impl Config {
    /// Aus den App-Einstellungen; die Anzahl wird auf 1..=[MAX_COUNT] begrenzt
    /// (eine von Hand verbogene Datei soll keine 10 000 Titel anhängen).
    pub fn from_settings(s: &AppSettings) -> Self {
        Self {
            count: s.autoplay_count.clamp(1, MAX_COUNT) as usize,
            whole_albums: s.autoplay_albums,
            strategy: s.autoplay_strategy,
            allow_duplicates: s.autoplay_allow_duplicates,
            only_similar: s.autoplay_only_similar,
        }
    }

    /// Radio: 20 Titel, ähnlich mit benanntem Ersatz. Die Warteschlange ist
    /// neu, „Doppelte“ gibt es dort also nicht (innerhalb des Radios kommt
    /// trotzdem jeder Titel nur einmal).
    pub fn radio() -> Self {
        Self {
            count: RADIO_COUNT,
            whole_albums: false,
            strategy: AutoplayStrategy::Similar,
            allow_duplicates: true,
            only_similar: false,
        }
    }
}

/// Soll Autoplay jetzt auslösen? Nur wenn eingeschaltet, NICHT bei
/// „Wiederholen“ (alle oder Titel – die Warteschlange endet dann nie) und
/// nur, wenn der laufende Titel der letzte der Warteschlange ist.
pub fn should_trigger(enabled: bool, repeat: RepeatMode, current_is_last: bool) -> bool {
    enabled && repeat == RepeatMode::Off && current_is_last
}

/// Ergebnis einer Zusammenstellung.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pick {
    pub tracks: Vec<Track>,
    /// Verwendete Quellen, jede einmal, in der Reihenfolge der ersten Nutzung.
    pub sources: Vec<Source>,
}

/// Vergleichsform für Genre und Künstler: ohne Ränder, klein geschrieben
/// (Unicode-fähig, „Björk“ == „BJÖRK“).
fn norm(s: &str) -> Option<String> {
    let n = s.trim().to_lowercase();
    (!n.is_empty()).then_some(n)
}

/// Album-Künstler, ersatzweise der Titel-Künstler (ältere gespeicherte
/// Titel und manche Server kennen keinen Album-Künstler).
fn album_artist_key(t: &Track) -> Option<String> {
    t.album_artist
        .as_deref()
        .and_then(norm)
        .or_else(|| t.artist.as_deref().and_then(norm))
}

fn genre_key(t: &Track) -> Option<String> {
    t.genre.as_deref().and_then(norm)
}

/// Alle Kandidaten in Strategie-Reihenfolge (mit Doppelten; die entfernt
/// [`pick`]). Verweise statt Kopien: Der Vorrat kann zehntausende Titel haben.
pub fn ordered_candidates<'a, R: Rng>(
    cfg: &Config,
    seed: &Track,
    similar: &'a [Track],
    pool: &'a [Track],
    rng: &mut R,
) -> Vec<(&'a Track, Source)> {
    let mut out: Vec<(&Track, Source)> = Vec::new();
    // Eine Stufe aus dem Vorrat: passende Titel, gemischt.
    let mut stage = |out: &mut Vec<(&'a Track, Source)>, src: Source, keep: &dyn Fn(&Track) -> bool| {
        let mut v: Vec<&'a Track> = pool.iter().filter(|t| keep(t)).collect();
        v.shuffle(rng);
        out.extend(v.into_iter().map(|t| (t, src)));
    };
    match cfg.strategy {
        AutoplayStrategy::Random => stage(&mut out, Source::Random, &|_| true),
        AutoplayStrategy::Similar => {
            out.extend(similar.iter().map(|t| (t, Source::ServerSimilar)));
            if !cfg.only_similar {
                if let Some(g) = genre_key(seed) {
                    stage(&mut out, Source::SameGenre, &|t| genre_key(t).as_ref() == Some(&g));
                }
                if let Some(a) = album_artist_key(seed) {
                    stage(&mut out, Source::SameAlbumArtist, &|t| album_artist_key(t).as_ref() == Some(&a));
                }
                stage(&mut out, Source::Random, &|_| true);
            }
        }
    }
    out
}

/// Stellt die Titel zusammen.
///
/// * `seed`: Ausgangstitel (bei Autoplay der laufende, letzte Titel). Er
///   selbst kommt nie noch einmal – direkt hintereinander ergibt keinen Sinn.
/// * `similar`: ähnliche Titel vom Server (leer offline oder wenn der
///   Server nichts weiß).
/// * `pool`: Vorrat für Genre/Künstler/Zufall (offline nur Downloads).
/// * `in_queue`: Song-IDs, die schon in der Warteschlange stehen. Ohne
///   „Doppelte erlauben“ kommen sie nicht noch einmal.
///
/// Ganze Alben: Für jeden Kandidaten kommt sein komplettes Album aus dem
/// Vorrat (nach CD und Titelnummer sortiert), bis mindestens `count` Titel
/// erreicht sind. Ein Album, das im Vorrat fehlt, wird übersprungen statt
/// halb angehängt. Ohne „Doppelte erlauben“ kommt das Album des
/// Ausgangstitels nicht gleich noch einmal.
pub fn pick<R: Rng>(
    cfg: &Config,
    seed: &Track,
    similar: &[Track],
    pool: &[Track],
    in_queue: &HashSet<String>,
    rng: &mut R,
) -> Pick {
    let mut out = Pick::default();
    if cfg.count == 0 {
        return out;
    }
    let blocked = |id: &str| id.is_empty() || id == seed.id || (!cfg.allow_duplicates && in_queue.contains(id));
    let mut taken: HashSet<String> = HashSet::new();
    let mut used_albums: HashSet<String> = HashSet::new();
    let note = |sources: &mut Vec<Source>, s: Source| {
        if !sources.contains(&s) {
            sources.push(s);
        }
    };

    for (t, src) in ordered_candidates(cfg, seed, similar, pool, rng) {
        if out.tracks.len() >= cfg.count {
            break;
        }
        if blocked(&t.id) || taken.contains(&t.id) {
            continue;
        }
        if !cfg.whole_albums {
            taken.insert(t.id.clone());
            out.tracks.push(t.clone());
            note(&mut out.sources, src);
            continue;
        }
        let Some(album_id) = t.album_id.as_deref().filter(|a| !a.is_empty()) else { continue };
        if !used_albums.insert(album_id.to_owned()) {
            continue;
        }
        if !cfg.allow_duplicates && seed.album_id.as_deref() == Some(album_id) {
            continue;
        }
        let mut album: Vec<&Track> = pool
            .iter()
            .filter(|p| p.album_id.as_deref() == Some(album_id) && !blocked(&p.id) && !taken.contains(&p.id))
            .collect();
        if album.is_empty() {
            continue;
        }
        album.sort_by(|a, b| {
            (a.disc_number.unwrap_or(1), a.track_number.unwrap_or(u32::MAX), &a.title)
                .cmp(&(b.disc_number.unwrap_or(1), b.track_number.unwrap_or(u32::MAX), &b.title))
        });
        // Doppelte IDs innerhalb eines Albums (kaputte Daten) nur einmal.
        for p in album {
            if taken.insert(p.id.clone()) {
                out.tracks.push(p.clone());
            }
        }
        note(&mut out.sources, src);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn tr(id: &str, genre: &str, album_artist: &str, album: &str, no: u32) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            genre: (!genre.is_empty()).then(|| genre.into()),
            album_artist: (!album_artist.is_empty()).then(|| album_artist.into()),
            album_id: (!album.is_empty()).then(|| album.into()),
            track_number: Some(no),
            ..Default::default()
        }
    }

    fn cfg(count: usize) -> Config {
        Config {
            count,
            whole_albums: false,
            strategy: AutoplayStrategy::Similar,
            allow_duplicates: false,
            only_similar: false,
        }
    }

    fn ids(p: &Pick) -> Vec<&str> {
        p.tracks.iter().map(|t| t.id.as_str()).collect()
    }

    fn rng() -> StdRng {
        StdRng::seed_from_u64(7)
    }

    /// Vorrat: 2 Titel gleiches Genre, 2 gleicher Album-Künstler, 3 andere.
    fn pool() -> Vec<Track> {
        vec![
            tr("g1", "Jazz", "X", "ax", 1),
            tr("g2", " jazz ", "Y", "ay", 1), // gleiches Genre trotz Schreibweise
            tr("k1", "Rock", "Miles", "am", 1),
            tr("k2", "Pop", "MILES", "am", 2),
            tr("r1", "Metal", "Z", "az", 1),
            tr("r2", "Metal", "Z", "az", 2),
            tr("r3", "Folk", "W", "aw", 1),
        ]
    }

    fn seed() -> Track {
        tr("seed", "Jazz", "Miles", "aseed", 1)
    }

    #[test]
    fn trigger_only_on_last_track_without_repeat() {
        assert!(should_trigger(true, RepeatMode::Off, true));
        assert!(!should_trigger(false, RepeatMode::Off, true), "Standard aus");
        assert!(!should_trigger(true, RepeatMode::All, true), "nicht bei „alle wiederholen“");
        assert!(!should_trigger(true, RepeatMode::One, true), "nicht bei „Titel wiederholen“");
        assert!(!should_trigger(true, RepeatMode::Off, false), "nur beim letzten Titel");
    }

    #[test]
    fn similar_order_server_then_genre_then_artist_then_random() {
        let similar = vec![tr("s1", "", "", "", 1), tr("s2", "", "", "", 1)];
        let p = pick(&cfg(7), &seed(), &similar, &pool(), &HashSet::new(), &mut rng());
        let got = ids(&p);
        assert_eq!(&got[..2], ["s1", "s2"], "Server-Reihenfolge zuerst");
        let mut genre: Vec<&str> = got[2..4].to_vec();
        genre.sort();
        assert_eq!(genre, ["g1", "g2"], "dann gleiches Genre");
        let mut artist: Vec<&str> = got[4..6].to_vec();
        artist.sort();
        assert_eq!(artist, ["k1", "k2"], "dann gleicher Album-Künstler");
        assert!(got[6].starts_with('r'), "dann Zufall");
        assert_eq!(
            p.sources,
            [Source::ServerSimilar, Source::SameGenre, Source::SameAlbumArtist, Source::Random]
        );
    }

    #[test]
    fn without_server_results_genre_comes_first() {
        let p = pick(&cfg(2), &seed(), &[], &pool(), &HashSet::new(), &mut rng());
        let mut got = ids(&p);
        got.sort();
        assert_eq!(got, ["g1", "g2"]);
        assert_eq!(p.sources, [Source::SameGenre]);
    }

    #[test]
    fn album_artist_falls_back_to_artist() {
        // Ausgangstitel ohne Genre und ohne Album-Künstler, nur Künstler.
        let s = Track { id: "seed".into(), artist: Some("Miles".into()), ..Default::default() };
        let p = pick(&cfg(2), &s, &[], &pool(), &HashSet::new(), &mut rng());
        let mut got = ids(&p);
        got.sort();
        assert_eq!(got, ["k1", "k2"]);
    }

    #[test]
    fn only_similar_really_only_similar() {
        let mut c = cfg(5);
        c.only_similar = true;
        // Server weiß nichts: Es kommt NICHTS (kein Ausweichen wie bei Feishin).
        let p = pick(&c, &seed(), &[], &pool(), &HashSet::new(), &mut rng());
        assert!(p.tracks.is_empty());
        // Server liefert zwei: genau die, auch wenn 5 gewünscht sind.
        let similar = vec![tr("s1", "", "", "", 1), tr("s2", "", "", "", 1)];
        let p = pick(&c, &seed(), &similar, &pool(), &HashSet::new(), &mut rng());
        assert_eq!(ids(&p), ["s1", "s2"]);
        assert_eq!(p.sources, [Source::ServerSimilar]);
    }

    #[test]
    fn random_strategy_ignores_similarity() {
        let mut c = cfg(7);
        c.strategy = AutoplayStrategy::Random;
        let similar = vec![tr("s1", "", "", "", 1)];
        let p = pick(&c, &seed(), &similar, &pool(), &HashSet::new(), &mut rng());
        assert_eq!(p.tracks.len(), 7);
        assert!(!ids(&p).contains(&"s1"), "Server-Ähnliche spielen bei „zufällig“ keine Rolle");
        assert_eq!(p.sources, [Source::Random]);
    }

    #[test]
    fn duplicates_are_skipped_unless_allowed() {
        let in_queue: HashSet<String> = ["g1".to_owned(), "s1".to_owned()].into();
        let similar = vec![tr("s1", "", "", "", 1), tr("s1", "", "", "", 1), tr("s2", "", "", "", 1)];
        let p = pick(&cfg(3), &seed(), &similar, &pool(), &in_queue, &mut rng());
        assert_eq!(ids(&p), ["s2", "g2", ids(&p)[2]]);
        assert!(!ids(&p).contains(&"g1") && !ids(&p).contains(&"s1"));

        let mut c = cfg(3);
        c.allow_duplicates = true;
        let p = pick(&c, &seed(), &similar, &pool(), &in_queue, &mut rng());
        // Erlaubt: s1 darf wieder, aber innerhalb der Auswahl nur einmal.
        assert_eq!(&ids(&p)[..2], ["s1", "s2"]);
    }

    #[test]
    fn seed_never_comes_again() {
        let mut c = cfg(10);
        c.allow_duplicates = true;
        let similar = vec![seed(), tr("s1", "", "", "", 1)];
        let mut pool = pool();
        pool.push(seed());
        let p = pick(&c, &seed(), &similar, &pool, &HashSet::new(), &mut rng());
        assert!(!ids(&p).contains(&"seed"));
    }

    #[test]
    fn offline_pool_means_only_downloads() {
        // Offline gibt es keine Server-Ähnlichen; der Vorrat sind die Downloads.
        let downloads = vec![tr("d1", "Jazz", "Q", "ad", 1), tr("d2", "Pop", "Q", "ad", 2)];
        let p = pick(&cfg(5), &seed(), &[], &downloads, &HashSet::new(), &mut rng());
        let mut got = ids(&p);
        got.sort();
        assert_eq!(got, ["d1", "d2"], "nur was heruntergeladen ist, auch wenn 5 gewünscht");
        // Offline + „nur ähnliche“: nichts.
        let mut c = cfg(5);
        c.only_similar = true;
        assert!(pick(&c, &seed(), &[], &downloads, &HashSet::new(), &mut rng()).tracks.is_empty());
    }

    #[test]
    fn whole_albums_in_track_order_until_count() {
        let mut c = cfg(3);
        c.whole_albums = true;
        let mut pool = pool();
        pool.push(tr("k3", "Rock", "Miles", "am", 3));
        // Server nennt einen Titel aus Album "am" (Mitte des Albums).
        let similar = vec![tr("k2", "", "", "am", 2)];
        let p = pick(&c, &seed(), &similar, &pool, &HashSet::new(), &mut rng());
        // Ganzes Album "am" in Titelfolge = 3 Titel = genug.
        assert_eq!(ids(&p), ["k1", "k2", "k3"]);

        // Mindestzahl 4: ein weiteres GANZES Album kommt dazu (nicht halb).
        c.count = 4;
        let p = pick(&c, &seed(), &similar, &pool, &HashSet::new(), &mut rng());
        assert_eq!(&ids(&p)[..3], ["k1", "k2", "k3"]);
        let rest = &p.tracks[3..];
        let album = rest[0].album_id.clone();
        assert!(rest.iter().all(|t| t.album_id == album), "zweites Album vollständig");
    }

    #[test]
    fn whole_albums_skip_missing_and_own_album() {
        let mut c = cfg(1);
        c.whole_albums = true;
        // Server-Titel aus einem Album, das im Vorrat fehlt, und das eigene Album.
        let similar = vec![tr("x", "", "", "fehlt", 1), tr("y", "", "", "aseed", 2)];
        let mut pool = pool();
        pool.push(tr("seed2", "Jazz", "Miles", "aseed", 2));
        let p = pick(&c, &seed(), &similar, &pool, &HashSet::new(), &mut rng());
        assert!(!ids(&p).contains(&"x"), "fehlendes Album nicht halb anhängen");
        assert!(!ids(&p).contains(&"seed2"), "eigenes Album nicht gleich nochmal");
        assert!(!p.tracks.is_empty(), "Ersatz aus Genre/Künstler kommt trotzdem");
    }

    #[test]
    fn count_is_clamped_from_settings() {
        let s = AppSettings { autoplay_count: 0, ..Default::default() };
        assert_eq!(Config::from_settings(&s).count, 1);
        let s = AppSettings { autoplay_count: 10_000, ..Default::default() };
        assert_eq!(Config::from_settings(&s).count, MAX_COUNT as usize);
        assert_eq!(Config::radio().count, RADIO_COUNT);
    }
}
