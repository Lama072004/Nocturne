//! Metadaten der heruntergeladenen Titel.
//!
//! Arbeitsteilung bei Downloads:
//!  - Android (Media3 `DownloadService`) lädt die AUDIODATEI im Hintergrund,
//!    auch wenn die App geschlossen ist, und setzt abgebrochene Downloads fort.
//!  - Rust merkt sich hier, WELCHE Titel heruntergeladen sind (Name, Album,
//!    Cover …), damit der Downloads-Tab und die Offline-Wiedergabe ohne
//!    Server funktionieren. Dazu kommt der Songtext je Download (Roadmap
//!    Punkt 9), damit er auch offline lesbar ist.
//!
//! Beides wird von Dart (`DownloadController`) zusammengehalten.

use anyhow::Result;

use crate::api::library;
use crate::api::models::Track;
use crate::core::{db, runtime};

/// Merkt einen Titel als heruntergeladen vor.
///
/// Bewusst OHNE Netz: Der Songtext kommt getrennt über
/// [`fetch_missing_lyrics`], damit ein langsamer Server den Start des
/// Downloads nicht aufhält.
pub fn save_download(track: Track) -> Result<()> {
    db::save_download(&track)
}

/// Entfernt einen Download samt gespeichertem Songtext.
pub fn remove_download(track_id: String) -> Result<()> {
    db::remove_download(&track_id)
}

/// Alle heruntergeladenen Titel, zuletzt hinzugefügte zuerst.
pub fn downloaded_tracks() -> Result<Vec<Track>> {
    db::downloads()
}

/// Holt die Songtexte aller Downloads, für die noch keiner gespeichert ist
/// (neue Downloads UND schon vorhandene – „nachholen“). Gibt zurück, für wie
/// viele Titel jetzt ein Text gespeichert ist.
///
/// Wann? Dart ruft das nach dem Start neuer Downloads und einmal beim
/// App-Start auf – kein Timer (Akku). Je Titel EINE kleine Anfrage, und nur
/// für Titel ohne Eintrag; was der Server nicht hat, wird als „keiner“
/// gemerkt und erst nach 30 Tagen erneut gefragt.
///
/// Offline oder beim ersten Netzfehler wird abgebrochen: Die übrigen
/// scheiterten genauso, und beim nächsten Anlass geht es dort weiter.
pub fn fetch_missing_lyrics() -> Result<u32> {
    // Nur ein Durchlauf gleichzeitig (Start und neuer Download kurz
    // hintereinander würden sonst dieselben Titel doppelt fragen).
    static RUNNING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = RUNNING.try_lock() else { return Ok(0) };
    if library::is_offline() {
        return Ok(0);
    }
    let Ok(client) = library::client() else { return Ok(0) };
    let mut stored = 0;
    for id in db::downloads_missing_lyrics()? {
        let Ok(text) = runtime::block_on_net(client.lyrics(&id)) else { break };
        // Inzwischen entfernt? Dann speichert das nichts (sonst bliebe ein
        // Text ohne Download liegen).
        let saved = db::save_lyrics_if_downloaded(&id, text.as_ref())?;
        if saved && text.as_ref().is_some_and(|l| !l.lines.is_empty()) {
            stored += 1;
        }
    }
    Ok(stored)
}
