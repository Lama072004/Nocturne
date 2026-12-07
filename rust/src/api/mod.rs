//! Öffentliche Schnittstelle für Dart.
//!
//! Faustregel für alle Funktionen hier:
//!  - `#[frb(sync)]` nur für Dinge, die sofort aus dem RAM kommen (z. B.
//!    Einstellungen lesen). Die blockieren die UI nicht spürbar.
//!  - Alles mit Netzwerk oder Datei ist eine normale Funktion -> läuft auf
//!    einem Hintergrund-Thread, Dart bekommt ein `Future`.

pub mod app;
pub mod downloads;
pub mod dsp;
/// Playlists bearbeiten, Bewertungen und Favoriten (mit Offline-Vormerken).
pub mod edits;
pub mod library;
pub mod local;
pub mod models;
/// Anpinnen und Playlist-Ordner (nur lokal).
pub mod organize;
/// „Auf anderem Gerät weiterhören“ (Subsonic savePlayQueue/getPlayQueue).
pub mod play_sync;
pub mod prefs;
pub mod queue;
/// Radio (Titel/Album/Künstler) und Autoplay am Ende der Warteschlange.
pub mod radio;
pub mod session;
pub mod settings;
pub mod smart;
/// Radiosender (Live-Streams) aus Navidrome. Nicht `radio` (Titel-Radio).
pub mod stations;
pub mod stats;
pub mod wrapped;
