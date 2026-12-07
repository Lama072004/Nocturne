//! Radio und Autoplay: holt die Zutaten (ähnliche Titel vom Server, Vorrat
//! aus Bibliothek oder Downloads) und lässt `core::autoplay` auswählen.
//!
//! * **Radio** (Menüeintrag bei Titel, Album, Künstler): 20 ähnliche Titel
//!   als neue Warteschlange. Kann der Server keine ähnlichen Titel (Plex)
//!   oder ist die App offline, kommt Ersatz – und das Ergebnis sagt in
//!   `sources`, WELCHER Ersatz („gleiches Genre“, „zufällig“). Die
//!   Oberfläche zeigt das an, statt „ähnlich“ vorzutäuschen.
//! * **Autoplay** läuft im Android-Dienst (`autoplay_for_entry`, über JNI),
//!   damit es auch ohne geöffnete App funktioniert (Bildschirm aus,
//!   Android Auto). Es gibt KEINEN zweiten Weg über Dart: Zwei Auslöser
//!   würden doppelt anhängen.
//!
//! Offline kommt alles nur aus den Downloads; der Server wird dann gar
//! nicht erst gefragt (spart Akku und Wartezeit auf eine Zeitüberschreitung).

use std::collections::{HashMap, HashSet};

use anyhow::Result;

use crate::api::library;
use crate::api::models::{RadioSeedKind, Track};
use crate::api::settings::{self, AutoplayStrategy};
use crate::core::autoplay::{self, Config, Source};
use crate::core::{db, runtime};

/// Woher die Titel eines Radios stammen (für den Hinweis in der Oberfläche).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioSource {
    /// Vom Server als ähnlich gemeldet.
    ServerSimilar,
    /// Ersatz: gleiches Genre.
    SameGenre,
    /// Ersatz: gleicher Album-Künstler.
    SameAlbumArtist,
    /// Ersatz: zufällig aus der Bibliothek (offline: aus den Downloads).
    Random,
}

impl From<Source> for RadioSource {
    fn from(s: Source) -> Self {
        match s {
            Source::ServerSimilar => Self::ServerSimilar,
            Source::SameGenre => Self::SameGenre,
            Source::SameAlbumArtist => Self::SameAlbumArtist,
            Source::Random => Self::Random,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RadioResult {
    /// Fertige Warteschlange. Beim Titel-Radio steht der Titel selbst vorne.
    pub tracks: Vec<Track>,
    /// Verwendete Quellen in der Reihenfolge ihrer ersten Nutzung.
    pub sources: Vec<RadioSource>,
    /// `true` = nur aus Downloads zusammengestellt (App offline).
    pub offline: bool,
}

/// Vorrat für Genre/Künstler/Zufall: offline die Downloads, sonst die lokale
/// Bibliothekskopie (fehlt sie – nie abgeglichen –, wenigstens die Downloads).
fn pool(offline: bool) -> Vec<Track> {
    if !offline {
        if let Ok(lib) = crate::api::local::tracks() {
            if !lib.is_empty() {
                return lib.as_ref().clone();
            }
        }
    }
    db::downloads().unwrap_or_default()
}

/// Ähnliche Titel vom Server – nur online und nur, wenn der Server das kann.
/// Fehler (Netz weg, Zeitüberschreitung) ergeben eine leere Liste: Dann
/// greift der benannte Ersatz, statt dass Radio/Autoplay ganz ausfällt.
fn server_similar(kind: RadioSeedKind, id: &str, count: u32, offline: bool) -> Vec<Track> {
    if offline || id.is_empty() {
        return Vec::new();
    }
    let Ok(c) = library::client() else { return Vec::new() };
    if !c.capabilities().similar_tracks {
        return Vec::new();
    }
    runtime::block_on_net(c.similar_tracks(kind, id, count)).unwrap_or_default()
}

/// Häufigster Wert (für das Genre eines Albums/Künstlers). Bei Gleichstand
/// gewinnt der zuerst gesehene, damit das Ergebnis stabil ist.
fn most_common<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut count: HashMap<&str, (usize, usize)> = HashMap::new();
    for (i, v) in values.enumerate() {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        count.entry(v).or_insert((0, i)).0 += 1;
    }
    count
        .into_iter()
        .max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(b.1 .1.cmp(&a.1 .1)))
        .map(|(v, _)| v.to_owned())
}

/// Ausgangstitel für Album/Künstler: Es gibt keinen einzelnen Titel, also
/// wird einer „gebaut“ – mit dem häufigsten Genre und dem Album-Künstler
/// der passenden Titel. Leere ID: Er kann nie selbst ausgeschlossen werden
/// müssen und wird nie gespielt.
pub(crate) fn synthetic_seed(kind: RadioSeedKind, id: &str, name: Option<&str>, pool: &[Track]) -> Track {
    let matching: Vec<&Track> = match kind {
        RadioSeedKind::Album => pool.iter().filter(|t| t.album_id.as_deref() == Some(id)).collect(),
        RadioSeedKind::Artist => pool
            .iter()
            .filter(|t| {
                t.artist_id.as_deref() == Some(id)
                    || name.is_some_and(|n| {
                        let n = n.trim().to_lowercase();
                        t.album_artist.as_deref().map(|a| a.trim().to_lowercase()) == Some(n.clone())
                            || t.artist.as_deref().map(|a| a.trim().to_lowercase()) == Some(n)
                    })
            })
            .collect(),
        RadioSeedKind::Track => pool.iter().filter(|t| t.id == id).collect(),
    };
    let genre = most_common(matching.iter().filter_map(|t| t.genre.as_deref()));
    let album_artist = match kind {
        RadioSeedKind::Artist => name.map(str::to_owned),
        _ => None,
    }
    .or_else(|| most_common(matching.iter().filter_map(|t| t.album_artist.as_deref().or(t.artist.as_deref()))));
    Track {
        id: String::new(),
        title: name.unwrap_or_default().to_owned(),
        genre,
        album_artist,
        album_id: (kind == RadioSeedKind::Album).then(|| id.to_owned()),
        ..Default::default()
    }
}

/// Startet ein Radio. `seed` ist beim Titel-Radio der angetippte Titel (die
/// Oberfläche hat ihn ohnehin), `name` bei Album/Künstler deren Name.
///
/// Leeres Ergebnis ist möglich (offline ohne Downloads); die Oberfläche
/// meldet das dann, statt eine leere Wiedergabe zu starten.
pub fn radio(kind: RadioSeedKind, id: String, seed: Option<Track>, name: Option<String>) -> Result<RadioResult> {
    let offline = library::is_offline();
    let pool = pool(offline);
    let base = match (kind, seed) {
        (RadioSeedKind::Track, Some(t)) => t,
        _ => {
            let mut s = synthetic_seed(kind, &id, name.as_deref(), &pool);
            if kind == RadioSeedKind::Track {
                // Titel ohne mitgegebenen Track (sollte nicht vorkommen):
                // wenigstens die ID, damit er nicht noch einmal kommt.
                s.id = id.clone();
            }
            s
        }
    };
    // Etwas mehr anfragen als gebraucht: Doppelte und der Titel selbst fallen weg.
    let similar = server_similar(kind, &id, (autoplay::RADIO_COUNT + 5) as u32, offline);
    let picked = autoplay::pick(
        &Config::radio(),
        &base,
        &similar,
        &pool,
        &HashSet::new(),
        &mut rand::thread_rng(),
    );
    let mut tracks = picked.tracks;
    if kind == RadioSeedKind::Track && !base.id.is_empty() && !base.title.is_empty() {
        tracks.insert(0, base);
    }
    Ok(RadioResult { tracks, sources: picked.sources.into_iter().map(Into::into).collect(), offline })
}

/// Autoplay, aufgerufen vom Android-Dienst, sobald Eintrag `entry_id` zu
/// spielen beginnt. Liefert die anzuhängenden Einträge als JSON oder `None`
/// (aus, nicht der letzte Titel, „Wiederholen“ an, nichts gefunden).
///
/// Läuft auf dem Netz-Thread des Dienstes, nie auf dem Haupt-Thread: Die
/// Anfrage nach ähnlichen Titeln kann Sekunden dauern.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn autoplay_for_entry(entry_id: &str) -> Option<String> {
    let s = settings::current();
    let (seed, in_queue) = crate::api::queue::autoplay_seed(entry_id, s.autoplay)?;
    let cfg = Config::from_settings(&s);
    let offline = library::is_offline();
    let pool = pool(offline);
    let similar = match cfg.strategy {
        // Für ganze Alben reichen wenige Ausgangstitel, für einzelne Titel
        // etwas Reserve für die, die schon in der Warteschlange stehen.
        AutoplayStrategy::Similar => {
            server_similar(RadioSeedKind::Track, &seed.id, (cfg.count as u32 * 2).clamp(10, 100), offline)
        }
        AutoplayStrategy::Random => Vec::new(),
    };
    let picked = autoplay::pick(&cfg, &seed, &similar, &pool, &in_queue, &mut rand::thread_rng());
    crate::api::queue::autoplay_append(entry_id, picked.tracks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tr(id: &str, genre: &str, artist: &str, album: &str, artist_id: &str) -> Track {
        Track {
            id: id.into(),
            genre: Some(genre.into()),
            artist: Some(artist.into()),
            album_id: Some(album.into()),
            artist_id: Some(artist_id.into()),
            ..Default::default()
        }
    }

    #[test]
    fn synthetic_seed_takes_most_common_genre() {
        let pool = vec![
            tr("1", "Jazz", "Miles", "a1", "m"),
            tr("2", "Jazz", "Miles", "a1", "m"),
            tr("3", "Fusion", "Miles", "a1", "m"),
            tr("4", "Rock", "Other", "a2", "o"),
        ];
        let s = synthetic_seed(RadioSeedKind::Album, "a1", Some("Kind of Blue"), &pool);
        assert_eq!(s.genre.as_deref(), Some("Jazz"));
        assert_eq!(s.album_artist.as_deref(), Some("Miles"));
        assert_eq!(s.album_id.as_deref(), Some("a1"));
        assert!(s.id.is_empty(), "künstlicher Titel hat keine ID");

        // Künstler über Namen (ohne passende ID), Groß-/Kleinschreibung egal.
        let s = synthetic_seed(RadioSeedKind::Artist, "unbekannt", Some("other"), &pool);
        assert_eq!(s.genre.as_deref(), Some("Rock"));
        assert_eq!(s.album_artist.as_deref(), Some("other"));

        // Nichts bekannt: kein Genre, Ersatz greift erst bei „zufällig“.
        let s = synthetic_seed(RadioSeedKind::Album, "fehlt", None, &pool);
        assert_eq!(s.genre, None);
    }

    #[test]
    fn most_common_is_stable_on_ties() {
        assert_eq!(most_common(["b", "a", "a", "b"].into_iter()).as_deref(), Some("b"));
        assert_eq!(most_common(["", " "].into_iter()), None);
    }
}
