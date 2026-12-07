//! Ordnen in der Bibliothek: Anpinnen und Playlist-Ordner.
//!
//! Beides liegt NUR in der App-Datenbank (Tabellen `library_pins`,
//! `playlist_folders`, `playlist_folder_items`, Schema v4), nicht am Server:
//!  - Pins sind eine persönliche Ansicht dieses Geräts.
//!  - Playlist-Ordner kann keiner der unterstützten Server speichern
//!    (Subsonic/Navidrome, Jellyfin, Emby und Plex kennen keine Ordner für
//!    Playlists). Siehe `ServerCapabilities::server_playlist_folders`.
//!
//! Die Datenbank-Datei liegt im App-Datenordner und wird von der Android-
//! Sicherung mitgenommen; Pins und Ordner überleben so einen Gerätewechsel.

use anyhow::Result;

use crate::core::db;

/// Was angepinnt werden kann.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinKind {
    /// Playlist am Server.
    Playlist,
    /// Smart-Playlist (lokal).
    Smart,
    Album,
    Artist,
}

/// Ein angepinnter Eintrag. Name und Cover werden mitgespeichert, damit die
/// Übersicht sofort (und offline) zeichnen kann, ohne den Server zu fragen.
#[derive(Debug, Clone)]
pub struct LibraryPin {
    pub kind: PinKind,
    pub id: String,
    pub name: String,
    pub cover_art_id: Option<String>,
}

/// Höchstens so viele Pins (gleiche Zahl wie in `db::MAX_PINS`).
#[flutter_rust_bridge::frb(sync)]
pub fn max_pins() -> u32 {
    db::MAX_PINS as u32
}

/// Alle Pins in der gewählten Reihenfolge (oben zuerst).
pub fn list_pins() -> Result<Vec<LibraryPin>> {
    Ok(db::pins()?
        .into_iter()
        .filter_map(|p| {
            Some(LibraryPin { kind: kind_from_key(&p.kind)?, id: p.item_id, name: p.name, cover_art_id: p.cover_art_id })
        })
        .collect())
}

/// Pinnt an (neu: ganz oben). Ist der Eintrag schon angepinnt, werden nur
/// Name und Cover aufgefrischt. Fehler, wenn schon [`max_pins`] erreicht ist.
pub fn pin_item(kind: PinKind, id: String, name: String, cover_art_id: Option<String>) -> Result<()> {
    db::pin_add(kind_key(kind), &id, &name, cover_art_id.as_deref())
}

pub fn unpin_item(kind: PinKind, id: String) -> Result<()> {
    db::pin_remove(kind_key(kind), &id)
}

/// Neue Reihenfolge, wie sie die Oberfläche nach dem Ziehen zeigt.
pub fn reorder_pins(order: Vec<LibraryPin>) -> Result<()> {
    let keys: Vec<(String, String)> = order.into_iter().map(|p| (kind_key(p.kind).to_owned(), p.id)).collect();
    db::pin_reorder(&keys)
}

/// Ein Playlist-Ordner samt den Playlists darin (in ihrer Reihenfolge).
#[derive(Debug, Clone)]
pub struct PlaylistFolder {
    pub id: String,
    pub name: String,
    pub playlist_ids: Vec<String>,
}

pub fn list_playlist_folders() -> Result<Vec<PlaylistFolder>> {
    let mut folders: Vec<PlaylistFolder> = db::folders()?
        .into_iter()
        .map(|f| PlaylistFolder { id: f.id, name: f.name, playlist_ids: Vec::new() })
        .collect();
    for (playlist_id, folder_id) in db::folder_items()? {
        if let Some(f) = folders.iter_mut().find(|f| f.id == folder_id) {
            f.playlist_ids.push(playlist_id);
        }
    }
    Ok(folders)
}

/// Legt einen Ordner an und gibt ihn zurück.
pub fn create_playlist_folder(name: String) -> Result<PlaylistFolder> {
    // Zeit + Zufall wie bei den Smart-Playlists: eindeutig genug, kein UUID-Crate.
    let id = format!("pf-{}-{:04x}", db::now_secs(), rand::random::<u16>());
    db::folder_create(&id, &name)?;
    Ok(PlaylistFolder { id, name: name.trim().to_owned(), playlist_ids: Vec::new() })
}

pub fn rename_playlist_folder(id: String, name: String) -> Result<()> {
    db::folder_rename(&id, &name)
}

/// Löscht nur den Ordner; die Playlists darin bleiben erhalten.
pub fn delete_playlist_folder(id: String) -> Result<()> {
    db::folder_delete(&id)
}

/// Legt Playlists in einen Ordner. `folder_id = None` nimmt sie heraus.
pub fn move_playlists_to_folder(playlist_ids: Vec<String>, folder_id: Option<String>) -> Result<()> {
    db::folder_move(&playlist_ids, folder_id.as_deref())
}

fn kind_key(kind: PinKind) -> &'static str {
    match kind {
        PinKind::Playlist => "playlist",
        PinKind::Smart => "smart",
        PinKind::Album => "album",
        PinKind::Artist => "artist",
    }
}

fn kind_from_key(key: &str) -> Option<PinKind> {
    Some(match key {
        "playlist" => PinKind::Playlist,
        "smart" => PinKind::Smart,
        "album" => PinKind::Album,
        "artist" => PinKind::Artist,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_and_folders_round_trip() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();

        pin_item(PinKind::Album, "a1".into(), "Album".into(), Some("c1".into())).unwrap();
        pin_item(PinKind::Smart, "s1".into(), "Smart".into(), None).unwrap();
        let pins = list_pins().unwrap();
        // Neu angepinnt steht oben.
        assert_eq!(pins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["s1", "a1"]);
        assert_eq!(pins[1].kind, PinKind::Album);

        reorder_pins(vec![pins[1].clone(), pins[0].clone()]).unwrap();
        assert_eq!(list_pins().unwrap()[0].id, "a1");
        unpin_item(PinKind::Album, "a1".into()).unwrap();
        assert_eq!(list_pins().unwrap().len(), 1);

        let f = create_playlist_folder("  Sport ".into()).unwrap();
        assert_eq!(f.name, "Sport");
        move_playlists_to_folder(vec!["p1".into(), "p2".into()], Some(f.id.clone())).unwrap();
        assert_eq!(list_playlist_folders().unwrap()[0].playlist_ids, ["p1", "p2"]);
        move_playlists_to_folder(vec!["p1".into()], None).unwrap();
        assert_eq!(list_playlist_folders().unwrap()[0].playlist_ids, ["p2"]);
        rename_playlist_folder(f.id.clone(), "Laufen".into()).unwrap();
        delete_playlist_folder(f.id).unwrap();
        assert!(list_playlist_folders().unwrap().is_empty());
    }
}
