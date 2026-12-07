//! Server-Adapter.
//!
//! WARUM ein `enum` statt eines Traits mit `dyn`?
//! Asynchrone Trait-Methoden lassen sich in Rust (noch) nicht bequem als
//! `dyn Trait` verwenden. Mit einem `enum` ist jeder Aufruf ein einfaches
//! `match`. Dazu kommt kein zusätzliches Crate (async-trait), und der
//! Compiler meldet sofort, wenn ein neuer Adapter eine Methode vergisst.
//!
//! Jeder Server bekommt eine Variante in [`ServerClient`]; die UI merkt davon
//! nichts, weil alle Adapter dieselben Typen aus `api::models` zurückgeben.
//!
//! * `subsonic`: Navidrome, Gonic, Airsonic, Ampache …
//! * `jellyfin`: Jellyfin UND Emby (fast gleiche API, ein Adapter mit
//!   [`jellyfin::Flavor`] für die Unterschiede)
//! * `plex`: Plex Media Server

pub mod jellyfin;
pub mod plex;
pub mod subsonic;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::api::models::{
    Album, AlbumDetail, Artist, ArtistDetail, Lyrics, Playlist, PlaylistDetail, RadioSeedKind,
    SearchResult, ServerCapabilities, ServerInfo, ServerKind, StarKind, Starred, Station, Track,
};
use crate::api::settings::StreamQuality;
use crate::core::playlist_edit::{self, PlaylistEntry};

/// Eine am Server gespeicherte Warteschlange (Subsonic `getPlayQueue`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemotePlayQueue {
    pub tracks: Vec<Track>,
    /// Song-ID des Titels, der lief.
    pub current_id: Option<String>,
    pub position_ms: i64,
    /// Wann der Stand gespeichert wurde (Unix-ms, Serveruhr). `None` = unbekannt.
    pub changed_ms: Option<i64>,
    /// Client, der gespeichert hat (Subsonic-Parameter `c`), z. B.
    /// „Nocturne (Pixel 8 #ab12)“ oder „Feishin“.
    pub changed_by: Option<String>,
}

/// Was zum Wiederverbinden gespeichert wird. Enthält KEIN Klartext-Passwort.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum SavedSession {
    Subsonic(subsonic::SubsonicCredentials),
    Jellyfin(jellyfin::JellyfinCredentials),
    Emby(jellyfin::JellyfinCredentials),
    Plex(plex::PlexCredentials),
}

pub enum ServerClient {
    Subsonic(subsonic::SubsonicClient),
    /// Beide Varianten teilen sich den Client; `Flavor` steckt darin.
    Jellyfin(jellyfin::JellyfinClient),
    Emby(jellyfin::JellyfinClient),
    Plex(plex::PlexClient),
}

/// Reicht einen Aufruf an den jeweiligen Adapter weiter.
///
/// Das Makro spart das immer gleiche `match self { Self::Subsonic(c) => … }`
/// in jeder Methode. Kommt ein Server dazu, wird nur HIER eine Zeile ergänzt.
macro_rules! dispatch {
    ($self:ident, $c:ident => $call:expr) => {
        match $self {
            ServerClient::Subsonic($c) => $call,
            ServerClient::Jellyfin($c) | ServerClient::Emby($c) => $call,
            ServerClient::Plex($c) => $call,
        }
    };
}

impl ServerClient {
    pub fn from_saved(saved: SavedSession) -> Result<Self> {
        Ok(match saved {
            SavedSession::Subsonic(c) => Self::Subsonic(subsonic::SubsonicClient::new(c)?),
            SavedSession::Jellyfin(c) => {
                Self::Jellyfin(jellyfin::JellyfinClient::new(jellyfin::Flavor::Jellyfin, c)?)
            }
            SavedSession::Emby(c) => Self::Emby(jellyfin::JellyfinClient::new(jellyfin::Flavor::Emby, c)?),
            SavedSession::Plex(c) => Self::Plex(plex::PlexClient::new(c)?),
        })
    }

    pub fn saved(&self) -> SavedSession {
        match self {
            Self::Subsonic(c) => SavedSession::Subsonic(c.credentials().clone()),
            Self::Jellyfin(c) => SavedSession::Jellyfin(c.credentials().clone()),
            Self::Emby(c) => SavedSession::Emby(c.credentials().clone()),
            Self::Plex(c) => SavedSession::Plex(c.credentials().clone()),
        }
    }

    pub async fn ping(&self) -> Result<ServerInfo> {
        dispatch!(self, c => c.ping().await)
    }

    pub async fn newest_albums(&self, count: u32) -> Result<Vec<Album>> {
        dispatch!(self, c => c.newest_albums(count).await)
    }

    pub async fn recent_albums(&self, count: u32) -> Result<Vec<Album>> {
        dispatch!(self, c => c.recent_albums(count).await)
    }

    pub async fn albums_page(&self, offset: u32, size: u32) -> Result<Vec<Album>> {
        dispatch!(self, c => c.albums_page(offset, size).await)
    }

    pub async fn album(&self, id: &str) -> Result<AlbumDetail> {
        dispatch!(self, c => c.album(id).await)
    }

    pub async fn artists(&self) -> Result<Vec<Artist>> {
        dispatch!(self, c => c.artists().await)
    }

    pub async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        dispatch!(self, c => c.artist(id).await)
    }

    pub async fn playlists(&self) -> Result<Vec<Playlist>> {
        dispatch!(self, c => c.playlists().await)
    }

    pub async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        dispatch!(self, c => c.playlist(id).await)
    }

    pub async fn create_playlist(&self, name: &str, song_ids: &[String]) -> Result<()> {
        dispatch!(self, c => c.create_playlist(name, song_ids).await)
    }

    pub async fn add_to_playlist(&self, playlist_id: &str, song_ids: &[String]) -> Result<()> {
        dispatch!(self, c => c.add_to_playlist(playlist_id, song_ids).await)
    }

    pub async fn starred(&self) -> Result<Starred> {
        dispatch!(self, c => c.starred().await)
    }

    pub async fn set_starred(&self, kind: StarKind, id: &str, starred: bool) -> Result<()> {
        dispatch!(self, c => c.set_starred(kind, id, starred).await)
    }

    pub async fn scrobble(&self, song_id: &str, time_ms: Option<i64>, submission: bool) -> Result<()> {
        dispatch!(self, c => c.scrobble(song_id, time_ms, submission).await)
    }

    pub async fn lyrics(&self, song_id: &str) -> Result<Option<Lyrics>> {
        dispatch!(self, c => c.lyrics(song_id).await)
    }

    pub async fn songs_page(&self, offset: u32, size: u32) -> Result<Vec<Track>> {
        dispatch!(self, c => c.songs_page(offset, size).await)
    }

    pub async fn write_playlist(
        &self,
        existing_id: Option<&str>,
        name: &str,
        song_ids: &[String],
    ) -> Result<Option<String>> {
        dispatch!(self, c => c.write_playlist(existing_id, name, song_ids).await)
    }

    pub async fn search(&self, query: &str) -> Result<SearchResult> {
        dispatch!(self, c => c.search(query).await)
    }

    // -----------------------------------------------------------------------
    // Bearbeiten: Playlists und Bewertungen
    // -----------------------------------------------------------------------

    /// Was dieser Server kann. Hängt nur von der Server-Art ab.
    ///
    /// Alle vier können Playlists bearbeiten und Titel bewerten. Album- und
    /// Künstler-Bewertungen: Subsonic nach API ("Ordner"; Navidrome nimmt
    /// Album-/Künstler-IDs an), Jellyfin/Emby über die Nutzerdaten jedes
    /// Eintrags, Plex über `/:/rate`. Playlist-Ordner kann keiner speichern.
    pub fn capabilities(&self) -> ServerCapabilities {
        let kind = match self {
            Self::Subsonic(_) => ServerKind::Subsonic,
            Self::Jellyfin(_) => ServerKind::Jellyfin,
            Self::Emby(_) => ServerKind::Emby,
            Self::Plex(_) => ServerKind::Plex,
        };
        ServerCapabilities {
            kind: Some(kind),
            edit_playlists: true,
            reorder_playlists: true,
            empty_playlists: kind != ServerKind::Plex,
            rate_tracks: true,
            rate_albums: true,
            rate_artists: true,
            server_playlist_folders: false,
            rating_is_favorite: kind == ServerKind::Plex,
            // Subsonic: getSimilarSongs(2) – ob Navidrome & Co. wirklich
            // etwas liefern, hängt von deren Einrichtung ab (externer Dienst);
            // leer heißt dann „Ersatz mit Namen“. Jellyfin/Emby: Instant Mix.
            // Plex: Ähnlichkeit nur mit Plex Pass/Sonic-Analyse über eine
            // undokumentierte Schnittstelle – nicht eingebaut, ehrlich `false`.
            similar_tracks: kind != ServerKind::Plex,
            // Nur die Subsonic-API kennt eine gespeicherte Warteschlange je
            // Nutzer (savePlayQueue/getPlayQueue). Jellyfin/Emby kennen nur
            // laufende Sitzungen (Fernsteuerung, bewusst nicht gewollt) und
            // SyncPlay (gemeinsames Hören live); Plex hat „PlayQueues“, aber
            // ohne Abruf „letzte Warteschlange des Nutzers“ – also nicht.
            play_queue_sync: kind == ServerKind::Subsonic,
        }
    }

    // -----------------------------------------------------------------------
    // Radio / Autoplay
    // -----------------------------------------------------------------------

    /// Ähnliche Titel laut Server. Leere Liste = der Server weiß nichts oder
    /// kann es nicht (siehe `capabilities().similar_tracks`).
    pub async fn similar_tracks(&self, kind: RadioSeedKind, id: &str, count: u32) -> Result<Vec<Track>> {
        match self {
            Self::Subsonic(c) => c.similar_tracks(kind, id, count).await,
            Self::Jellyfin(c) | Self::Emby(c) => c.instant_mix(id, count).await,
            Self::Plex(_) => Ok(Vec::new()),
        }
    }

    // -----------------------------------------------------------------------
    // Radiosender (nur Subsonic/Navidrome)
    // -----------------------------------------------------------------------
    // Jellyfin, Emby und Plex haben keine vergleichbare Senderliste
    // (dort sind es Live-TV-Kanäle mit Tuner) – die App blendet den Bereich aus.

    /// Sender des Servers; `None` = dieser Server kann das nicht.
    pub async fn radio_stations(&self) -> Result<Option<Vec<Station>>> {
        match self {
            Self::Subsonic(c) => c.radio_stations().await,
            _ => Ok(None),
        }
    }

    /// Darf dieses Konto Sender verwalten?
    pub async fn can_manage_stations(&self) -> bool {
        match self {
            Self::Subsonic(c) => c.is_admin().await,
            _ => false,
        }
    }

    pub async fn save_radio_station(
        &self,
        id: Option<&str>,
        name: &str,
        stream_url: &str,
        home_page_url: &str,
    ) -> Result<()> {
        match self {
            Self::Subsonic(c) => c.save_radio_station(id, name, stream_url, home_page_url).await,
            _ => anyhow::bail!("Dieser Server kennt keine Radiosender"),
        }
    }

    pub async fn delete_radio_station(&self, id: &str) -> Result<()> {
        match self {
            Self::Subsonic(c) => c.delete_radio_station(id).await,
            _ => anyhow::bail!("Dieser Server kennt keine Radiosender"),
        }
    }

    /// Schlüssel für den Sender-Zwischenspeicher; `None` = keine Sender möglich.
    pub fn station_cache_key(&self) -> Option<String> {
        match self {
            Self::Subsonic(c) => Some(c.account_key()),
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // Geräteübergreifend weitermachen
    // -----------------------------------------------------------------------

    /// Speichert die Warteschlange am Server. Nur Subsonic; sonst ein
    /// Fehler (die Aufrufer prüfen vorher `play_queue_sync`).
    pub async fn save_play_queue(
        &self,
        song_ids: &[String],
        current: Option<&str>,
        position_ms: i64,
        client: &str,
    ) -> Result<()> {
        match self {
            Self::Subsonic(c) => c.save_play_queue(song_ids, current, position_ms, client).await,
            _ => anyhow::bail!("Dieser Server kann keine Warteschlange speichern"),
        }
    }

    /// Am Server gespeicherte Warteschlange; `None` = keine oder nicht unterstützt.
    pub async fn get_play_queue(&self) -> Result<Option<RemotePlayQueue>> {
        match self {
            Self::Subsonic(c) => c.get_play_queue().await,
            _ => Ok(None),
        }
    }

    pub async fn playlist_entries(&self, id: &str) -> Result<Vec<PlaylistEntry>> {
        dispatch!(self, c => c.playlist_entries(id).await)
    }

    /// Entfernt die Titel an `indices`. `expected` ist die Titelliste, wie
    /// die App sie zeigt; weicht der Server davon ab, wird abgebrochen
    /// (siehe `playlist_edit::check_unchanged`).
    pub async fn remove_from_playlist(&self, id: &str, indices: &[u32], expected: &[String]) -> Result<()> {
        let entries = self.playlist_entries(id).await?;
        playlist_edit::check_unchanged(&entries, expected)?;
        let indices = playlist_edit::valid_indices(indices, entries.len())?;
        if indices.is_empty() {
            return Ok(());
        }
        match self {
            Self::Subsonic(c) => c.remove_playlist_indices(id, &indices).await,
            Self::Jellyfin(c) | Self::Emby(c) => {
                c.remove_playlist_entries(id, &playlist_edit::entry_ids(&entries, &indices)).await
            }
            Self::Plex(c) => c.remove_playlist_entries(id, &playlist_edit::entry_ids(&entries, &indices)).await,
        }
    }

    /// Verschiebt einen Titel von `from` nach `to` (Zählung nach dem
    /// Herausnehmen, wie `Vec::remove` + `Vec::insert`).
    pub async fn move_in_playlist(&self, id: &str, from: u32, to: u32, expected: &[String]) -> Result<()> {
        let entries = self.playlist_entries(id).await?;
        playlist_edit::check_unchanged(&entries, expected)?;
        if from == to {
            return Ok(());
        }
        match self {
            // Subsonic kann nicht verschieben: neue Reihenfolge komplett schreiben.
            Self::Subsonic(c) => {
                let ids: Vec<String> = entries.iter().map(|e| e.track_id.clone()).collect();
                c.replace_playlist_tracks(id, &playlist_edit::apply_move(&ids, from, to)?).await
            }
            Self::Jellyfin(c) | Self::Emby(c) => {
                let entry = entries.get(from as usize).ok_or_else(|| anyhow::anyhow!("Ungültige Position"))?;
                playlist_edit::apply_move(&entries, from, to)?; // prüft `to`
                c.move_playlist_entry(id, &entry.entry_id, to).await
            }
            Self::Plex(c) => {
                let after = playlist_edit::plex_move_after(&entries, from, to)?;
                c.move_playlist_entry(id, &entries[from as usize].entry_id, after.as_deref()).await
            }
        }
    }

    /// Ersetzt den Inhalt einer Playlist durch `song_ids` (gesammeltes
    /// Verschieben). Prüft vorher wie oben, dass niemand dazwischen kam.
    ///
    /// Datenverlust bei Abbruch ausgeschlossen: Subsonic ersetzt in EINER
    /// Anfrage (`createPlaylist` mit `playlistId`). Jellyfin/Emby und Plex
    /// leeren die Playlist nie, sondern hängen an, löschen gezielt und
    /// verschieben einzeln (siehe `core::playlist_edit::sync_plan`).
    pub async fn set_playlist_tracks(&self, id: &str, song_ids: &[String], expected: &[String]) -> Result<()> {
        let entries = self.playlist_entries(id).await?;
        playlist_edit::check_unchanged(&entries, expected)?;
        dispatch!(self, c => c.replace_playlist_tracks(id, song_ids).await)
    }

    pub async fn rename_playlist(&self, id: &str, name: &str) -> Result<()> {
        dispatch!(self, c => c.rename_playlist(id, name).await)
    }

    pub async fn delete_playlist(&self, id: &str) -> Result<()> {
        dispatch!(self, c => c.delete_playlist(id).await)
    }

    /// Bewertung 1–5 setzen, 0 entfernt sie.
    pub async fn set_rating(&self, kind: StarKind, id: &str, rating: u32) -> Result<()> {
        dispatch!(self, c => c.set_rating(kind, id, rating.min(5)).await)
    }

    pub fn cover_url(&self, cover_id: &str, size: u32) -> String {
        dispatch!(self, c => c.cover_url(cover_id, size))
    }

    pub fn stream_url(&self, song_id: &str, quality: StreamQuality) -> String {
        dispatch!(self, c => c.stream_url(song_id, quality))
    }
}
