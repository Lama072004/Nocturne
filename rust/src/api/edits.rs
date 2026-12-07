//! Bearbeiten am Server: Playlists ändern, Titel/Alben/Künstler bewerten und
//! Favoriten setzen – Letzteres auch offline.
//!
//! # Playlists
//! Jede Änderung, die sich auf Positionen bezieht (entfernen, verschieben),
//! bekommt die Titelliste mit, wie die App sie gerade zeigt (`expected`).
//! Der Adapter liest die Playlist vorher neu und bricht ab, wenn sie am
//! Server inzwischen anders aussieht. WARUM? Subsonic entfernt nach Position.
//! Hat ein anderes Gerät dazwischen etwas geändert, träfe die Position einen
//! falschen Titel – das wäre stiller Datenverlust.
//!
//! # Offline: Bewertungen und Favoriten vormerken
//! Ist kein Netz da, wird die Änderung in `pending_edits` vorgemerkt und
//! später mit [`flush_pending_edits`] nachgereicht (beim Wiederverbinden und
//! beim Start, angestoßen von Dart – kein eigener Timer, Akku). Je Ding und
//! Art zählt nur der letzte Wert: Fünfmal offline umschalten schickt später
//! genau eine Anfrage.
//!
//! Playlists werden dagegen NICHT offline bearbeitet: Positionen lassen sich
//! nicht sicher nachreichen, wenn sich die Playlist inzwischen geändert hat.
//! Die Oberfläche sperrt das Bearbeiten offline mit einem Hinweis.

use std::sync::Mutex;

use anyhow::{anyhow, Result};

use crate::api::library;
use crate::api::models::{ServerCapabilities, StarKind};
use crate::core::{db, runtime};

// ---------------------------------------------------------------------------
// Fähigkeiten
// ---------------------------------------------------------------------------

/// Was der angemeldete Server kann. `sync`: Hängt nur von der Server-Art ab,
/// kein Netz nötig. Nicht angemeldet = alles `false`.
#[flutter_rust_bridge::frb(sync)]
pub fn server_capabilities() -> ServerCapabilities {
    library::client().map(|c| c.capabilities()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Playlists bearbeiten
// ---------------------------------------------------------------------------

/// Entfernt die Titel an den Positionen `indices` (0-basiert).
/// `expected` = Titel-IDs in der Reihenfolge, die die App zeigt.
pub fn remove_from_playlist(playlist_id: String, indices: Vec<u32>, expected: Vec<String>) -> Result<()> {
    let c = library::client()?;
    runtime::block_on_net(c.remove_from_playlist(&playlist_id, &indices, &expected))
}

/// Verschiebt einen Titel. `to` zählt wie bei `List.insert` nach dem
/// Herausnehmen (so liefert es auch `ReorderableList`, nach der üblichen
/// Korrektur `if (to > from) to -= 1`).
pub fn move_in_playlist(playlist_id: String, from: u32, to: u32, expected: Vec<String>) -> Result<()> {
    let c = library::client()?;
    runtime::block_on_net(c.move_in_playlist(&playlist_id, from, to, &expected))
}

/// Schreibt die komplette Titelfolge neu (gesammeltes Verschieben mehrerer
/// ausgewählter Titel). Die Titel selbst bleiben dieselben, nur die Folge
/// ändert sich – deshalb dieselbe Prüfung wie oben.
pub fn set_playlist_tracks(playlist_id: String, song_ids: Vec<String>, expected: Vec<String>) -> Result<()> {
    let mut a = song_ids.clone();
    let mut b = expected.clone();
    a.sort();
    b.sort();
    if a != b {
        // Schutz gegen Fehler in der Oberfläche: Diese Funktion darf nur
        // umsortieren, nie Titel verlieren oder verdoppeln.
        return Err(anyhow!("Die neue Reihenfolge passt nicht zur Playlist"));
    }
    let c = library::client()?;
    runtime::block_on_net(c.set_playlist_tracks(&playlist_id, &song_ids, &expected))
}

pub fn rename_playlist(playlist_id: String, name: String) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("Bitte einen Namen eingeben"));
    }
    let c = library::client()?;
    runtime::block_on_net(c.rename_playlist(&playlist_id, name))?;
    // Angepinnte und vorgemerkte Einträge zeigen sonst den alten Namen.
    db::rename_playlist_refs(&playlist_id, name)?;
    Ok(())
}

/// Löscht eine Playlist am Server. Danach räumt die App ihre eigenen
/// Verweise auf (Ordner, Pins, "offline aktuell halten"). War es das
/// Spiegelbild einer Smart-Playlist, wird das Spiegeln abgeschaltet –
/// sonst legte die App sie beim nächsten Öffnen still wieder an.
pub fn delete_playlist(playlist_id: String) -> Result<()> {
    let c = library::client()?;
    runtime::block_on_net(c.delete_playlist(&playlist_id))?;
    db::forget_playlist(&playlist_id)?;
    for mut smart in db::smart_playlists()? {
        if smart.server_playlist_id.as_deref() == Some(playlist_id.as_str()) {
            smart.server_playlist_id = None;
            smart.mirror_to_server = false;
            db::save_smart_playlist(&smart)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Bewertungen und Favoriten (mit Vormerken)
// ---------------------------------------------------------------------------

/// Ergebnis einer Bewertung/eines Favoriten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Der Server hat die Änderung angenommen.
    Sent,
    /// Kein Netz: vorgemerkt, wird später nachgereicht.
    Queued,
}

/// Welche Art Änderung vorgemerkt ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingAction {
    Star,
    Rating,
}

/// Eine vorgemerkte Änderung. Die Oberfläche legt sie über die Daten vom
/// Server, damit z. B. ein offline gesetztes Herz sichtbar bleibt.
#[derive(Debug, Clone)]
pub struct PendingEdit {
    pub action: PendingAction,
    pub kind: StarKind,
    pub item_id: String,
    /// Favorit: 1 = ja, 0 = nein. Bewertung: 0–5 (0 = entfernt).
    pub value: u32,
}

/// Favorit setzen oder entfernen. `offline = true` (Dart weiß, dass kein Netz
/// da ist) merkt sofort vor, ohne einen zum Scheitern verurteilten Versuch.
pub fn set_starred_synced(kind: StarKind, id: String, starred: bool, offline: bool) -> Result<SyncOutcome> {
    let c = library::client()?;
    let outcome = send_or_queue(PendingAction::Star, kind, &id, starred as u32, offline, || {
        runtime::block_on(c.set_starred(kind, &id, starred))
    })?;
    if kind == StarKind::Track {
        update_library_copy(&id, Some(starred), None);
    }
    Ok(outcome)
}

/// Bewertung 1–5 setzen, 0 entfernt sie. Sonst wie [`set_starred_synced`].
pub fn set_rating(kind: StarKind, id: String, rating: u32, offline: bool) -> Result<SyncOutcome> {
    let rating = rating.min(5);
    let c = library::client()?;
    let outcome = send_or_queue(PendingAction::Rating, kind, &id, rating, offline, || {
        runtime::block_on(c.set_rating(kind, &id, rating))
    })?;
    if kind == StarKind::Track {
        update_library_copy(&id, None, Some(rating));
    }
    Ok(outcome)
}

/// Alle noch nicht gesendeten Änderungen (für die Anzeige).
pub fn pending_edits() -> Result<Vec<PendingEdit>> {
    Ok(db::pending_edits(u32::MAX)?.into_iter().filter_map(|row| to_pending(&row)).collect())
}

/// Reicht vorgemerkte Änderungen nach, älteste zuerst. Gibt die Zahl der
/// erfolgreich gesendeten zurück.
///
/// Bei einem Netzfehler wird abgebrochen (die übrigen scheitern sonst auch,
/// jeder Versuch kostet Akku). Lehnt der Server eine Änderung ab (z. B. der
/// Titel wurde gelöscht), zählt das als Fehlversuch; nach
/// [`MAX_ATTEMPTS`] wird sie verworfen, damit sie nicht ewig hängt.
pub fn flush_pending_edits() -> u32 {
    // Nur EIN Nachreichen zur selben Zeit (wie bei den Scrobbles):
    // `try_lock`, weil ein laufendes die neuen Einträge ohnehin mitnimmt.
    static FLUSHING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = FLUSHING.try_lock() else { return 0 };
    let Ok(c) = library::client() else { return 0 };
    let sent = flush_with(|row, action, kind, value| {
        let _send = SEND.lock().unwrap_or_else(|e| e.into_inner());
        let result = match action {
            PendingAction::Star => runtime::block_on(c.set_starred(kind, &row.item_id, value != 0)),
            PendingAction::Rating => runtime::block_on(c.set_rating(kind, &row.item_id, value)),
        };
        classify(result)
    });
    if sent > 0 {
        crate::api::local::invalidate();
    }
    sent
}

/// Höchstens so viele abgelehnte Versuche, dann wird die Änderung verworfen.
const MAX_ATTEMPTS: i64 = 5;

/// Hält Senden + Aufräumen einer Änderung zusammen. WARUM? Sonst könnte das
/// Nachreichen einen ALTEN Wert schicken, während der Nutzer gerade online
/// einen neuen setzt – und der alte käme als letzter am Server an.
static SEND: Mutex<()> = Mutex::new(());

/// Wie ein Sendeversuch ausging.
#[derive(Debug, Clone, PartialEq)]
enum Attempt {
    Ok,
    /// Server nicht erreichbar: vormerken bzw. liegen lassen.
    Offline,
    /// Server hat geantwortet, aber abgelehnt (Text ohne Zugangsdaten).
    Rejected(String),
}

/// Herzstück von [`set_starred_synced`]/[`set_rating`], ohne Netz testbar.
fn send_or_queue(
    action: PendingAction,
    kind: StarKind,
    id: &str,
    value: u32,
    offline: bool,
    send: impl FnOnce() -> Result<()>,
) -> Result<SyncOutcome> {
    let (action_key, kind_key) = (action_key(action), kind_key(kind));
    if offline {
        db::queue_edit(action_key, kind_key, id, value as i64)?;
        return Ok(SyncOutcome::Queued);
    }
    let _send = SEND.lock().unwrap_or_else(|e| e.into_inner());
    match classify(send()) {
        Attempt::Ok => {
            // Eine ältere Vormerkung für dasselbe Ding ist jetzt überholt.
            db::clear_pending_edit(action_key, kind_key, id)?;
            Ok(SyncOutcome::Sent)
        }
        Attempt::Offline => {
            db::queue_edit(action_key, kind_key, id, value as i64)?;
            Ok(SyncOutcome::Queued)
        }
        Attempt::Rejected(msg) => Err(anyhow!(msg)),
    }
}

/// Geht die Warteschlange durch; `send` schickt eine Änderung.
fn flush_with(mut send: impl FnMut(&db::PendingEditRow, PendingAction, StarKind, u32) -> Attempt) -> u32 {
    let Ok(rows) = db::pending_edits(200) else { return 0 };
    let mut sent = 0;
    for row in rows {
        let Some(edit) = to_pending(&row) else {
            // Unbekannter Eintrag (z. B. von einer neueren App-Version): weg damit.
            let _ = db::delete_pending_edit(row.id, row.value);
            continue;
        };
        match send(&row, edit.action, edit.kind, edit.value) {
            Attempt::Ok => {
                let _ = db::delete_pending_edit(row.id, row.value);
                sent += 1;
            }
            Attempt::Offline => break,
            Attempt::Rejected(_) => {
                if db::bump_pending_edit(row.id).unwrap_or(MAX_ATTEMPTS) >= MAX_ATTEMPTS {
                    let _ = db::delete_pending_edit(row.id, row.value);
                }
            }
        }
    }
    sent
}

/// Netzfehler oder Ablehnung? Nur bei Ersterem lohnt sich Vormerken.
///
/// WARUM hier und nicht über `block_on_net`? Das wandelt den Fehler in Text
/// um (um Zugangsdaten aus Adressen zu entfernen) und verliert dabei den
/// `reqwest`-Fehlertyp. Wir prüfen erst den Typ und säubern danach den Text.
fn classify(result: Result<()>) -> Attempt {
    let Err(e) = result else { return Attempt::Ok };
    let network = e.chain().any(|cause| {
        cause.downcast_ref::<reqwest::Error>().is_some_and(|r| {
            let gateway = r.status().is_some_and(|s| matches!(s.as_u16(), 502..=504));
            r.is_connect() || r.is_timeout() || gateway || (r.is_request() && r.status().is_none())
        })
    });
    if network {
        Attempt::Offline
    } else {
        Attempt::Rejected(runtime::scrub_urls(&format!("{e:#}")))
    }
}

/// Lokale Titel-Kopie nachziehen (Smart-Playlists rechnen darauf). Fehler
/// sind hier nicht schlimm: Der nächste Abgleich bringt den Stand ohnehin.
fn update_library_copy(id: &str, starred: Option<bool>, rating: Option<u32>) {
    if db::update_library_track(id, starred, rating).is_ok() {
        crate::api::local::invalidate();
    }
}

fn action_key(a: PendingAction) -> &'static str {
    match a {
        PendingAction::Star => "star",
        PendingAction::Rating => "rating",
    }
}

fn kind_key(k: StarKind) -> &'static str {
    match k {
        StarKind::Track => "track",
        StarKind::Album => "album",
        StarKind::Artist => "artist",
    }
}

fn to_pending(row: &db::PendingEditRow) -> Option<PendingEdit> {
    let action = match row.action.as_str() {
        "star" => PendingAction::Star,
        "rating" => PendingAction::Rating,
        _ => return None,
    };
    let kind = match row.kind.as_str() {
        "track" => StarKind::Track,
        "album" => StarKind::Album,
        "artist" => StarKind::Artist,
        _ => return None,
    };
    Some(PendingEdit { action, kind, item_id: row.item_id.clone(), value: row.value.clamp(0, 5) as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Echter Verbindungsfehler: Port 1 auf dem eigenen Rechner ist zu.
    fn connect_error() -> anyhow::Error {
        runtime::block_on(async {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap();
            client.get("http://127.0.0.1:1/rest/ping?u=a&t=geheim").send().await.map(|_| ()).map_err(anyhow::Error::from)
        })
        .unwrap_err()
    }

    #[test]
    fn network_errors_are_queued_server_errors_are_not() {
        assert_eq!(classify(Ok(())), Attempt::Ok);
        // Auch mit zusätzlichem Kontext darum herum erkannt.
        assert_eq!(classify(Err(connect_error().context("Favorit setzen"))), Attempt::Offline);
        match classify(Err(anyhow!("Server: Titel nicht gefunden"))) {
            Attempt::Rejected(msg) => assert!(msg.contains("nicht gefunden")),
            other => panic!("erwartet Ablehnung, war {other:?}"),
        }
    }

    #[test]
    fn offline_changes_are_queued_and_flushed_once() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();

        // Offline bekannt: kein Sendeversuch.
        let out = send_or_queue(PendingAction::Star, StarKind::Track, "t1", 1, true, || {
            panic!("darf nicht senden")
        })
        .unwrap();
        assert_eq!(out, SyncOutcome::Queued);
        // Netzfehler beim Senden: ebenfalls vorgemerkt.
        let out = send_or_queue(PendingAction::Rating, StarKind::Album, "a1", 4, false, || Err(connect_error()))
            .unwrap();
        assert_eq!(out, SyncOutcome::Queued);
        // Nochmal umgeschaltet: ersetzt die alte Vormerkung.
        send_or_queue(PendingAction::Star, StarKind::Track, "t1", 0, true, || Ok(())).unwrap();
        assert_eq!(pending_edits().unwrap().len(), 2);
        assert_eq!(pending_edits().unwrap()[0].value, 0);

        // Erster Versuch: Netz weg → nichts gesendet, nichts verloren.
        assert_eq!(flush_with(|_, _, _, _| Attempt::Offline), 0);
        assert_eq!(pending_edits().unwrap().len(), 2);

        // Zweiter Versuch: beide gehen raus, jede genau einmal.
        let mut seen = Vec::new();
        let sent = flush_with(|row, action, kind, value| {
            seen.push((row.item_id.clone(), action, kind, value));
            Attempt::Ok
        });
        assert_eq!(sent, 2);
        assert_eq!(
            seen,
            vec![
                ("t1".to_owned(), PendingAction::Star, StarKind::Track, 0),
                ("a1".to_owned(), PendingAction::Rating, StarKind::Album, 4),
            ]
        );
        assert!(pending_edits().unwrap().is_empty());
    }

    #[test]
    fn online_success_clears_older_queue_and_rejections_give_up() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();

        send_or_queue(PendingAction::Rating, StarKind::Track, "t1", 2, true, || Ok(())).unwrap();
        // Jetzt online gesetzt: Die alte Vormerkung darf nicht später die
        // neue Bewertung überschreiben.
        let out = send_or_queue(PendingAction::Rating, StarKind::Track, "t1", 5, false, || Ok(())).unwrap();
        assert_eq!(out, SyncOutcome::Sent);
        assert!(pending_edits().unwrap().is_empty());

        // Vom Server abgelehnt (online): Fehler an die Oberfläche, nicht vormerken.
        let err = send_or_queue(PendingAction::Star, StarKind::Artist, "x", 1, false, || Err(anyhow!("verboten")))
            .unwrap_err();
        assert!(err.to_string().contains("verboten"));
        assert!(pending_edits().unwrap().is_empty());

        // Beim Nachreichen abgelehnt: nach MAX_ATTEMPTS Versuchen verworfen.
        send_or_queue(PendingAction::Star, StarKind::Track, "weg", 1, true, || Ok(())).unwrap();
        for _ in 0..MAX_ATTEMPTS - 1 {
            flush_with(|_, _, _, _| Attempt::Rejected("nicht gefunden".into()));
            assert_eq!(pending_edits().unwrap().len(), 1);
        }
        flush_with(|_, _, _, _| Attempt::Rejected("nicht gefunden".into()));
        assert!(pending_edits().unwrap().is_empty());
    }
}
