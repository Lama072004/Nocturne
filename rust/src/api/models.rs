//! Gemeinsame Datentypen, die zwischen Rust und Dart ausgetauscht werden.
//!
//! WARUM liegen die Typen im `api`-Modul? flutter_rust_bridge erzeugt Dart-
//! Klassen für alles, was es unter `crate::api` findet. Liegen sie hier, sind
//! sie automatisch auf beiden Seiten identisch – keine doppelte Pflege.
//!
//! Die Typen sind bewusst server-NEUTRAL: Egal ob Navidrome, Jellyfin oder
//! Plex – die UI sieht immer dieselben Strukturen. Jeder Server-Adapter
//! übersetzt seine eigene Antwort in diese Typen.
//!
//! `Serialize`/`Deserialize` brauchen wir, um Titel in der lokalen Datenbank
//! abzulegen (Downloads, Hörverlauf): So lassen sie sich auch offline anzeigen.

use serde::{Deserialize, Serialize};

/// Welche Art von Server angebunden ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerKind {
    /// Navidrome, Gonic, Airsonic, Ampache, Nextcloud Music … (Subsonic-API)
    Subsonic,
    Jellyfin,
    Emby,
    Plex,
}

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub kind: ServerKind,
    /// Z. B. "navidrome" – OpenSubsonic-Server melden ihren Namen.
    pub server_type: Option<String>,
    pub server_version: Option<String>,
    pub api_version: String,
    /// OpenSubsonic-Erweiterungen (synchrone Songtexte, ReplayGain-Felder …).
    pub open_subsonic: bool,
}

/// ReplayGain-Werte eines Titels (aus den Datei-Tags, vom Server geliefert).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplayGainInfo {
    pub track_gain_db: Option<f32>,
    pub album_gain_db: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_peak: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    /// ID für das Cover. Nicht immer gleich der Album-ID, deshalb getrennt.
    pub cover_art_id: Option<String>,
    pub duration_secs: Option<u32>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub starred: bool,
    pub replay_gain: Option<ReplayGainInfo>,
    /// Bewertung 1–5 am Server (für Smart-Playlists).
    pub user_rating: Option<u32>,
    /// Wiedergaben laut Server (zählt auch andere Apps mit).
    pub play_count: Option<u32>,
    /// Wann der Titel zur Bibliothek kam (Unix-Sekunden).
    pub added_at: Option<i64>,
    /// Album-Künstler (bei Samplern z. B. „Various Artists“), falls der
    /// Server ihn liefert. Gebraucht für Autoplay („gleicher Album-Künstler“).
    /// Fehlt er (ältere gespeicherte Titel, Server ohne Angabe), nimmt die
    /// Logik ersatzweise `artist`. `serde(default)` oben: alte JSON-Zeilen
    /// in der Datenbank bleiben lesbar.
    pub album_artist: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub year: Option<u32>,
    pub song_count: Option<u32>,
    pub duration_secs: Option<u32>,
    pub starred: bool,
    /// Eigene Bewertung 1–5, falls der Server Alben bewerten kann.
    pub user_rating: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AlbumDetail {
    pub album: Album,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub cover_art_id: Option<String>,
    pub album_count: Option<u32>,
    pub starred: bool,
    /// Eigene Bewertung 1–5, falls der Server Künstler bewerten kann.
    pub user_rating: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ArtistDetail {
    pub artist: Artist,
    pub albums: Vec<Album>,
}

#[derive(Debug, Clone, Default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub song_count: Option<u32>,
    pub duration_secs: Option<u32>,
    pub cover_art_id: Option<String>,
    pub owner: Option<String>,
    /// `true`, wenn der angemeldete Nutzer diese Playlist NICHT ändern darf
    /// (fremde Playlist, Smart-Playlist des Servers, nur geteilt zum Lesen).
    /// Die App blendet dann alle Bearbeiten-Knöpfe aus, statt erst beim
    /// Speichern mit einem Fehler zu scheitern.
    pub read_only: bool,
}

#[derive(Debug, Clone)]
pub struct PlaylistDetail {
    pub playlist: Playlist,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResult {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

/// Alle Favoriten des Nutzers.
#[derive(Debug, Clone, Default)]
pub struct Starred {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
}

/// Eine Zeile Songtext.
///
/// `Serialize`/`Deserialize`: Songtexte heruntergeladener Titel liegen für
/// die Offline-Anzeige in der Datenbank (Tabelle `lyrics`, Schema v5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    /// Startzeit in ms. `None` bei nicht synchronisierten Texten.
    pub start_ms: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lyrics {
    /// `true` = Zeilen haben Zeitstempel und können mitlaufen.
    pub synced: bool,
    pub lines: Vec<LyricLine>,
}

/// Was der angebundene Server beim Bearbeiten kann.
///
/// WARUM als eigener Typ? Die Oberfläche soll Knöpfe für Dinge, die ein
/// Server nicht kann, gar nicht erst zeigen (statt sie anzubieten und dann
/// mit einem Fehler zu scheitern). Die Antwort hängt nur von der Server-Art
/// ab und kommt deshalb sofort, ohne Netz.
#[derive(Debug, Clone, Default)]
pub struct ServerCapabilities {
    /// `None` = nicht angemeldet.
    pub kind: Option<ServerKind>,
    /// Titel entfernen, umbenennen, löschen.
    pub edit_playlists: bool,
    /// Titel per Ziehen umsortieren.
    pub reorder_playlists: bool,
    /// Kann der Server eine LEERE Playlist anlegen? (Plex nicht.)
    pub empty_playlists: bool,
    pub rate_tracks: bool,
    pub rate_albums: bool,
    pub rate_artists: bool,
    /// Kann der Server Playlist-Ordner speichern? Bei keinem der vier
    /// unterstützten Server-Arten der Fall: Ordner liegen dann nur in der App.
    pub server_playlist_folders: bool,
    /// Plex kennt kein eigenes "Favorit": 5 Sterne und Herz sind dort
    /// dasselbe. Die Oberfläche weist darauf hin.
    pub rating_is_favorite: bool,
    /// Kann der Server ähnliche Titel liefern (Radio, Autoplay „ähnlich“)?
    /// Ohne diese Fähigkeit weicht die App auf gleiches Genre/gleichen
    /// Künstler/Zufall aus und SAGT das.
    pub similar_tracks: bool,
    /// Kann der Server die Warteschlange für „auf anderem Gerät
    /// weiterhören“ speichern? (Nur Subsonic: savePlayQueue/getPlayQueue.)
    pub play_queue_sync: bool,
}

/// Wovon ein Radio ausgeht (Menüeintrag „Radio“ bei Titel, Album, Künstler).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioSeedKind {
    Track,
    Album,
    Artist,
}

/// Was favorisiert werden kann (Subsonic braucht je Art einen anderen Parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarKind {
    Track,
    Album,
    Artist,
}

/// Wiederholen wie bei Spotify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    /// Album/Playlist beginnt nach dem letzten Titel von vorne.
    All,
    /// Der aktuelle Titel läuft in Dauerschleife.
    One,
}

/// Ein Internet-Radiosender, wie er in Navidrome eingetragen ist (Subsonic
/// `getInternetRadioStations`). Kein Titel: Er hat keine Länge, lässt sich
/// nicht laden und kommt nie in die Warteschlange.
///
/// `Serialize`: Die Liste wird lokal zwischengespeichert, damit sie offline
/// (ausgegraut) und für den Wiedergabe-Dienst verfügbar ist.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub stream_url: String,
    /// Webseite des Senders, falls angegeben.
    pub home_page_url: Option<String>,
}
