//! Interne Logik ohne direkten Dart-Zugriff.
//!
//! Alles hier ist für flutter_rust_bridge unsichtbar. Die öffentliche
//! Schnittstelle zur UI liegt in `crate::api` und ruft diese Module auf.
//! So bleibt die Logik testbar, ohne dass man die Brücke braucht.

/// Autoplay und Radio: welche Titel kommen (reine Regeln, ohne Netz).
pub mod autoplay;
/// Sichern und Wiederherstellen (Roadmap Punkt 7): Inhalt der Backup-Datei.
pub mod backup;
pub mod browse;
pub mod db;
/// „Lange nicht gehört“ (Roadmap Punkt 8): Auswahl aus dem Verlauf.
pub mod forgotten;
/// Wachstum der Bibliothek (Roadmap Punkt 6): Kurve aus dem Hinzugefügt-Datum.
pub mod growth;
/// „Auf anderem Gerät weiterhören“: wann anbieten, was speichern.
pub mod play_sync;
pub mod playlist_edit;
pub mod queue;
pub mod runtime;
/// Besseres Shuffle (Roadmap Punkt 10): Regeln fürs Mischen.
pub mod shuffle;
pub mod smart;
/// Radiosender: Adressen auflösen, prüfen, Hörzeit summieren.
pub mod stations;
pub mod storage;
pub mod wrapped;
