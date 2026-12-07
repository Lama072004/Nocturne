//! Lokale SQLite-Datenbank.
//!
//! Hier liegt alles, was der Server nicht (oder nicht offline) liefern kann:
//!  - `plays`             : eigener Hörverlauf -> Statistik-Tab, Smart-Playlists,
//!                          Jahresrückblick. Seit Schema v3 steht hier JEDE
//!                          Wiedergabe über 30 s; die Spalte `counted` sagt, ob
//!                          sie auch nach der Scrobble-Regel zählt (siehe unten).
//!  - `pending_scrobbles` : Wiedergaben, die dem Server noch gemeldet werden müssen
//!                          (z. B. weil offline gehört wurde)
//!  - `downloads`         : Metadaten der heruntergeladenen Titel, damit der
//!                          Downloads-Tab ohne Netz funktioniert
//!  - `radio_listens`     : Hörzeit je Radiosender (Schema v3; geschrieben wird
//!                          sie erst von der späteren Radio-Funktion)
//!  - `year_reviews`      : fertige Jahresrückblicke („Dein Jahr in Klang“),
//!                          damit frühere Jahre unverändert abrufbar bleiben
//!  - `library_pins`      : (v4) in der Bibliothek oben angepinnte Playlists,
//!                          Alben und Künstler, höchstens 20, mit Reihenfolge
//!  - `playlist_folders`,
//!    `playlist_folder_items`: (v4) Playlist-Ordner. Kein unterstützter Server
//!                          kann Ordner speichern, deshalb liegen sie hier.
//!  - `pending_edits`     : (v4) offline gesetzte Bewertungen und Favoriten,
//!                          die dem Server noch gemeldet werden müssen
//!  - `lyrics`            : (v5) Songtexte heruntergeladener Titel, damit sie
//!                          offline lesbar sind; verschwinden mit dem Download
//!
//! Ins Backup (`core::backup`) gehen: Hörverlauf, Radio-Hörzeiten,
//! Jahresrückblicke, Smart-Playlists, Pins, Playlist-Ordner, vorgemerkte
//! Playlists, vorgemerkte Änderungen (`pending_edits`, vom Nutzer so
//! festgelegt: Eine offline gesetzte Bewertung soll eine Neuinstallation
//! überstehen) und die Merkzettel der Oberfläche (`meta` mit `pref:`).
//! NICHT hinein: `library` und `downloads` (kommen vom Server), `lyrics`
//! (hängt an den Downloads), `pending_scrobbles` (gehören zur Anmeldung).
//!
//! Der Hörverlauf wird NIE automatisch gekürzt (kein DELETE auf `plays`
//! außer dem Entfernen von Testdaten im Debug-Werkzeug). Darauf verlässt sich
//! der Jahresrückblick: Ein früheres Jahr lässt sich jederzeit neu rechnen.
//!
//! Die Audiodateien selbst liegen NICHT hier, sondern im Media3-Cache auf
//! der Android-Seite. Die Datenbank kennt nur, WAS heruntergeladen ist.
//!
//! WARUM SQLite und nicht JSON-Dateien wie bei den Einstellungen?
//! Der Verlauf wächst unbegrenzt, und die Statistik braucht Auswertungen
//! ("Top-Künstler der letzten 30 Tage"). Genau dafür ist SQL gemacht; eine
//! JSON-Datei müsste jedes Mal komplett gelesen und geschrieben werden.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use rusqlite::{params, Connection};

use crate::api::models::Track;

/// Eine einzige Verbindung für die ganze App, hinter einem Mutex.
/// Die App schreibt selten (ein Eintrag pro gehörtem Titel); ein
/// Verbindungs-Pool wäre hier nur unnötiger Aufwand.
static DB: Mutex<Option<Connection>> = Mutex::new(None);

/// Aktuelle Schema-Version. Bei Änderungen am Schema hochzählen und in
/// `migrate` einen neuen Schritt ergänzen. Bestehende Daten bleiben so erhalten.
pub(crate) const SCHEMA_VERSION: i32 = 5;

/// Nur für Tests: Alle Tests, die die GLOBALE Verbindung (`DB`) benutzen,
/// halten diese Sperre. `cargo test` führt Tests parallel aus; ohne Sperre
/// würde ein Test die Datenbank eines anderen mitten im Lauf ersetzen.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn open(dir: &Path) -> Result<()> {
    let conn = Connection::open(dir.join("library.db"))?;
    // WAL: Schreiben blockiert Lesen nicht, und ein Absturz mitten im
    // Schreiben beschädigt die Datenbank nicht.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // NORMAL statt FULL: deutlich weniger Schreibzugriffe auf den Flash-
    // Speicher (Akku, Lebensdauer). Im schlimmsten Fall geht bei einem
    // Stromausfall der allerletzte Eintrag verloren, die DB bleibt heil.
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    migrate(&conn)?;
    *DB.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn);
    Ok(())
}

/// Nur für Tests: Datenbank im Arbeitsspeicher.
#[cfg(test)]
pub fn open_in_memory() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    migrate(&conn)?;
    *DB.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn);
    Ok(())
}

/// Führt EINEN Migrationsschritt aus und merkt sich danach seine Nummer –
/// beides zusammen in einer Transaktion.
///
/// WARUM? Stürzt die App mitten in einer Migration ab, darf beim nächsten
/// Start nicht derselbe Schritt noch einmal laufen ("Tabelle existiert
/// schon" -> die App würde nie wieder starten). In der Transaktion gilt:
/// entweder ist der ganze Schritt samt neuer Nummer gespeichert oder gar
/// nichts davon.
fn step(conn: &Connection, version: i32, sql: &str) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(sql)?;
    tx.pragma_update(None, "user_version", version)?;
    tx.commit()?;
    Ok(())
}

fn migrate(conn: &Connection) -> Result<()> {
    migrate_to(conn, SCHEMA_VERSION)
}

/// Bringt die Datenbank bis einschließlich Version `target`.
///
/// WARUM mit Ziel statt immer bis zum Ende? Der Migrationstest baut damit
/// eine echte v2-Datenbank, füllt sie mit Daten wie eine alte App-Version
/// und prüft dann den Schritt v2 -> v3. So wird genau der Weg getestet, den
/// ein Gerät beim Update nimmt.
fn migrate_to(conn: &Connection, target: i32) -> Result<()> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < 1 && target >= 1 {
        step(conn, 1,
            "CREATE TABLE plays (
                id            INTEGER PRIMARY KEY,
                track_id      TEXT NOT NULL,
                -- Namen zusätzlich als Spalten, damit die Statistik gruppieren
                -- kann, ohne das JSON jedes Eintrags zu lesen.
                title         TEXT NOT NULL,
                artist        TEXT,
                artist_id     TEXT,
                album         TEXT,
                album_id      TEXT,
                cover_art_id  TEXT,
                -- Unix-Zeit in Sekunden
                played_at     INTEGER NOT NULL,
                listened_secs INTEGER NOT NULL,
                -- Kompletter Titel, damit man ihn aus dem Verlauf abspielen kann.
                track_json    TEXT NOT NULL
            );
            CREATE INDEX plays_played_at ON plays(played_at);

            CREATE TABLE pending_scrobbles (
                id       INTEGER PRIMARY KEY,
                track_id TEXT NOT NULL,
                time_ms  INTEGER NOT NULL
            );

            CREATE TABLE downloads (
                track_id   TEXT PRIMARY KEY,
                track_json TEXT NOT NULL,
                added_at   INTEGER NOT NULL
            );",
        )?;
    }
    if version < 2 && target >= 2 {
        step(conn, 2,
            "-- Lokale Kopie aller Titel-Metadaten des Servers. Darauf rechnen
            -- die Smart-Playlists (auch offline).
            CREATE TABLE library (
                track_id   TEXT PRIMARY KEY,
                track_json TEXT NOT NULL
            );
            CREATE TABLE smart_playlists (
                id         TEXT PRIMARY KEY,
                json       TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            -- Kleine Schlüssel/Wert-Ablage, z. B. Zeitpunkt des letzten Abgleichs.
            CREATE TABLE meta (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            -- Server-Playlists, die offline aktuell gehalten werden sollen.
            CREATE TABLE pinned_playlists (
                id   TEXT PRIMARY KEY,
                name TEXT NOT NULL
            );
            CREATE INDEX plays_track ON plays(track_id);",
        )?;
    }
    if version < 3 && target >= 3 {
        step(conn, 3,
            "-- Ab v3 schreibt der Wiedergabe-Dienst JEDE Wiedergabe über 30 s
            -- (für den Jahresrückblick). Statistik-Tab, Smart-Playlists,
            -- Verlauf und Scrobbling sollen aber ihre alte Regel behalten
            -- (halbe Länge oder 4 Minuten). `counted` trennt beides.
            -- DEFAULT 1: Alle Einträge aus v1/v2 wurden nur geschrieben, WEIL
            -- sie diese Regel erfüllt haben – sie zählen also weiter.
            ALTER TABLE plays ADD COLUMN counted INTEGER NOT NULL DEFAULT 1;

            -- Genre und Erscheinungsjahr als eigene Spalten, damit der
            -- Rückblick sie ohne JSON-Lesen je Zeile auswerten kann.
            ALTER TABLE plays ADD COLUMN genre TEXT;
            ALTER TABLE plays ADD COLUMN year INTEGER;

            -- Vorhandene Zeilen aus dem gespeicherten Titel-JSON nachfüllen.
            -- `json_valid`: Ein einziger kaputter Eintrag würde json_extract
            -- sonst mit Fehler abbrechen lassen – und damit die ganze
            -- Migration (die App startete nie wieder). Kaputte Zeilen
            -- bleiben einfach ohne Genre/Jahr.
            -- NULLIF: Leere Genres und Jahr 0 (so liefern manche Server
            -- \"unbekannt\") gelten als nicht vorhanden.
            UPDATE plays SET
                genre = NULLIF(TRIM(CAST(json_extract(track_json, '$.genre') AS TEXT)), ''),
                year  = NULLIF(CAST(json_extract(track_json, '$.year') AS INTEGER), 0)
            WHERE json_valid(track_json);

            -- Statistik-Abfragen filtern jetzt immer auf `counted = 1` und
            -- einen Zeitraum.
            CREATE INDEX plays_counted_at ON plays(counted, played_at);

            -- Hörzeit je Radiosender. Getrennt von `plays`, weil ein Sender
            -- keine Titel hat: Er zählt weder in die Titel-Statistik noch
            -- ins Scrobbling, nur als Dauer. `listened_at` = Unix-Sekunden
            -- am ENDE des gemessenen Abschnitts (wie `plays.played_at`).
            CREATE TABLE radio_listens (
                id           INTEGER PRIMARY KEY,
                station_id   TEXT NOT NULL,
                station_name TEXT,
                secs         INTEGER NOT NULL,
                listened_at  INTEGER NOT NULL
            );
            CREATE INDEX radio_listens_at ON radio_listens(listened_at);

            -- Fertige Jahresrückblicke: nach dem Stichtag (15.12.) einmal
            -- gerechnet und dann unverändert wieder gezeigt.
            CREATE TABLE year_reviews (
                year       INTEGER PRIMARY KEY,
                json       TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );",
        )?;
    }
    if version < 4 && target >= 4 {
        // Nur NEUE Tabellen, keine Änderung an bestehenden: Der Schritt kann
        // keine vorhandenen Daten verändern oder verlieren.
        step(conn, 4,
            "-- In der Bibliothek oben angepinnte Einträge (höchstens 20, die
            -- Grenze prüft der Code). `kind`: 'playlist', 'smart', 'album'
            -- oder 'artist'. Name und Cover stehen mit darin, damit die
            -- Liste auch offline und ohne Abfrage am Server sofort steht.
            -- `position`: 0 = ganz oben.
            CREATE TABLE library_pins (
                kind         TEXT NOT NULL,
                item_id      TEXT NOT NULL,
                name         TEXT NOT NULL,
                cover_art_id TEXT,
                position     INTEGER NOT NULL,
                created_at   INTEGER NOT NULL,
                PRIMARY KEY (kind, item_id)
            );

            -- Playlist-Ordner. Nur in der App gespeichert: Keiner der
            -- unterstützten Server (Subsonic, Jellyfin, Emby, Plex) kennt
            -- Ordner für Playlists.
            CREATE TABLE playlist_folders (
                id         TEXT PRIMARY KEY,
                name       TEXT NOT NULL,
                position   INTEGER NOT NULL,
                created_at INTEGER NOT NULL
            );
            -- Welche Playlist in welchem Ordner liegt. Eine Playlist liegt in
            -- höchstens EINEM Ordner (Primärschlüssel). Löschen eines Ordners
            -- entfernt nur diese Zuordnungen, nie die Playlists selbst.
            CREATE TABLE playlist_folder_items (
                playlist_id TEXT PRIMARY KEY,
                folder_id   TEXT NOT NULL,
                position    INTEGER NOT NULL
            );
            CREATE INDEX playlist_folder_items_folder
                ON playlist_folder_items(folder_id, position);

            -- Offline gesetzte Bewertungen/Favoriten. Je Ding und Art nur
            -- EINE Zeile (UNIQUE): Wer offline dreimal umschaltet, schickt
            -- später nur den letzten Stand. `action`: 'star' (value 0/1)
            -- oder 'rating' (value 0–5, 0 = entfernen). `kind`: 'track',
            -- 'album', 'artist'. `attempts` zählt Ablehnungen des Servers,
            -- damit ein dauerhaft abgelehnter Eintrag nicht ewig bleibt.
            CREATE TABLE pending_edits (
                id         INTEGER PRIMARY KEY,
                action     TEXT NOT NULL,
                kind       TEXT NOT NULL,
                item_id    TEXT NOT NULL,
                value      INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                attempts   INTEGER NOT NULL DEFAULT 0,
                UNIQUE (action, kind, item_id)
            );",
        )?;
    }
    if version < 5 && target >= 5 {
        // Wieder nur NEUES: eine Tabelle und ein Index. Bestehende Zeilen
        // werden nicht angefasst.
        step(conn, 5,
            "-- Songtexte heruntergeladener Titel (Roadmap Punkt 9), damit sie
            -- offline lesbar sind. `found` = 0 heißt: Der Server hatte keinen
            -- Text (gemerkt, damit nicht bei jedem Start erneut gefragt wird;
            -- nach 30 Tagen wird nochmal nachgesehen). `lines_json` ist die
            -- Zeilenliste mit Startzeiten in ms (bei synchronen Texten).
            -- Gelöscht wird die Zeile zusammen mit dem Download.
            CREATE TABLE lyrics (
                track_id   TEXT PRIMARY KEY,
                found      INTEGER NOT NULL,
                synced     INTEGER NOT NULL DEFAULT 0,
                lines_json TEXT NOT NULL DEFAULT '[]',
                fetched_at INTEGER NOT NULL
            );
            -- „Lange nicht gehört“ gruppiert den Verlauf nach Album.
            CREATE INDEX plays_album ON plays(album_id);",
        )?;
    }
    debug_assert!(SCHEMA_VERSION == 5, "neuer Schritt in migrate() vergessen?");
    Ok(())
}

/// Nur für Tests anderer Module: frische, voll migrierte Datenbank im
/// Speicher – unabhängig von der globalen Verbindung (keine Sperre nötig).
#[cfg(test)]
pub(crate) fn test_connection() -> Connection {
    let conn = Connection::open_in_memory().expect("Speicher-DB");
    migrate(&conn).expect("Migration");
    conn
}

/// Führt `f` mit der Datenbankverbindung aus.
pub fn with<T>(f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let guard = DB.lock().unwrap_or_else(|e| e.into_inner());
    let conn = guard.as_ref().ok_or_else(|| anyhow!("Datenbank ist nicht geöffnet"))?;
    f(conn)
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Hörverlauf
// ---------------------------------------------------------------------------

/// Scrobble-Regel (wie Last.fm): mindestens die Hälfte des Titels ODER
/// 4 Minuten gehört – in ganzen Sekunden (für Aufrufer, die nur Sekunden
/// kennen, z. B. die Testdaten des Rückblicks). Rechnet über
/// [`counts_as_scrobble_ms`], damit es nur EINE Regel gibt.
pub fn counts_as_scrobble(listened_secs: u32, duration_secs: Option<u32>) -> bool {
    counts_as_scrobble_ms(
        u64::from(listened_secs) * 1000,
        duration_secs.map(|d| u64::from(d) * 1000),
    )
}

/// Scrobble-Regel in Millisekunden: mindestens die Hälfte der Länge ODER
/// 4 Minuten gehört. `duration_ms` = `None` oder 0: Länge unbekannt, dann
/// gilt nur die 4-Minuten-Grenze.
///
/// WARUM Millisekunden? Wer gehörte Zeit und Länge VOR dem Vergleich auf
/// ganze Sekunden abschneidet, verschiebt die Grenze: 99,999 s von 199,998 s
/// sind genau die Hälfte, abgeschnitten aber 99 von 199 – und der Titel
/// zählte nicht (Review R-001). Die Entscheidung fällt deshalb auf den
/// Rohwerten; erst danach wird für die Datenbank auf Sekunden gekürzt.
///
/// WARUM hier und nicht im Dienst? Der Dienst meldet auch Wiedergaben, die
/// nur für den Rückblick zählen; die Unterscheidung steht an einer Stelle
/// und ist hier getestet.
pub fn counts_as_scrobble_ms(listened_ms: u64, duration_ms: Option<u64>) -> bool {
    const SCROBBLE_MIN_MS: u64 = 4 * 60 * 1000;
    if listened_ms == 0 {
        return false;
    }
    listened_ms >= SCROBBLE_MIN_MS
        || duration_ms.is_some_and(|d| d > 0 && listened_ms.saturating_mul(2) >= d)
}

/// Schreibt eine Wiedergabe in den Verlauf.
///
/// `counted`: erfüllt sie die Scrobble-Regel (halbe Länge oder 4 Minuten)?
/// Nur solche Zeilen sieht die bisherige Statistik; der Jahresrückblick
/// sieht alle (ab 30 s, siehe `core::wrapped`).
pub fn record_play(track: &Track, listened_secs: u32, played_at: i64, counted: bool) -> Result<()> {
    with(|c| insert_play(c, track, listened_secs, played_at, counted))
}

/// Gemeinsamer Schreibweg für echte Wiedergaben und Testdaten.
fn insert_play(
    c: &Connection,
    track: &Track,
    listened_secs: u32,
    played_at: i64,
    counted: bool,
) -> Result<()> {
    // Genre/Jahr wie bei der Migration bereinigen: leer bzw. 0 = unbekannt.
    let genre = track.genre.as_deref().map(str::trim).filter(|g| !g.is_empty());
    let year = track.year.filter(|y| *y > 0);
    c.execute(
        "INSERT INTO plays (track_id, title, artist, artist_id, album, album_id,
                            cover_art_id, played_at, listened_secs, track_json,
                            counted, genre, year)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            track.id,
            track.title,
            track.artist,
            track.artist_id,
            track.album,
            track.album_id,
            track.cover_art_id,
            played_at,
            listened_secs,
            serde_json::to_string(track)?,
            counted,
            genre,
            year,
        ],
    )?;
    Ok(())
}

/// Zuletzt gehörte Titel, neueste zuerst: (Titel, Zeitpunkt in Sekunden).
/// Nur Wiedergaben nach der Scrobble-Regel – der Verlauf sieht aus wie vor v3.
pub fn recent_plays(limit: u32) -> Result<Vec<(Track, i64)>> {
    with(|c| {
        let mut stmt = c.prepare(
            "SELECT track_json, played_at FROM plays WHERE counted = 1
             ORDER BY played_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (json, at) = row?;
            // Ein kaputter Eintrag soll nicht den ganzen Verlauf unlesbar machen.
            if let Ok(t) = serde_json::from_str::<Track>(&json) {
                out.push((t, at));
            }
        }
        Ok(out)
    })
}

/// Eine Zeile einer Bestenliste.
pub struct TopRow {
    pub id: Option<String>,
    pub name: String,
    pub subtitle: Option<String>,
    pub cover_art_id: Option<String>,
    pub plays: u32,
    pub listened_secs: u32,
}

/// Wonach die Bestenliste gruppiert wird.
#[derive(Clone, Copy)]
pub enum TopBy {
    Track,
    Artist,
    Album,
}

pub fn top(by: TopBy, since: i64, limit: u32) -> Result<Vec<TopRow>> {
    // Die Spaltennamen kommen aus diesem festen `match`, nie aus
    // Nutzereingaben. Deshalb ist das Zusammensetzen des SQL hier sicher.
    let (id, name, subtitle, group) = match by {
        TopBy::Track => ("track_id", "title", "artist", "track_id"),
        TopBy::Artist => ("artist_id", "artist", "NULL", "artist"),
        TopBy::Album => ("album_id", "album", "artist", "COALESCE(album_id, album)"),
    };
    let sql = format!(
        "SELECT {id}, {name}, {subtitle}, MAX(cover_art_id), COUNT(*), SUM(listened_secs)
         FROM plays
         WHERE counted = 1 AND played_at >= ?1 AND {name} IS NOT NULL
         GROUP BY {group}
         ORDER BY COUNT(*) DESC, SUM(listened_secs) DESC
         LIMIT ?2"
    );
    with(|c| {
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt.query_map(params![since, limit], |r| {
            Ok(TopRow {
                id: r.get(0)?,
                name: r.get(1)?,
                subtitle: r.get(2)?,
                cover_art_id: r.get(3)?,
                plays: r.get(4)?,
                listened_secs: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// (Anzahl Wiedergaben, gehörte Sekunden) seit `since`.
pub fn totals(since: i64) -> Result<(u32, u64)> {
    with(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(listened_secs), 0) FROM plays
             WHERE counted = 1 AND played_at >= ?1",
            [since],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
}

/// Wiedergaben pro Kalendertag ("2026-11-13", Anzahl) in Ortszeit, für die Heatmap.
pub fn plays_per_day(since: i64) -> Result<Vec<(String, u32)>> {
    with(|c| {
        let mut stmt = c.prepare(
            "SELECT strftime('%Y-%m-%d', played_at, 'unixepoch', 'localtime') AS day, COUNT(*)
             FROM plays WHERE counted = 1 AND played_at >= ?1 GROUP BY day ORDER BY day",
        )?;
        let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Wiedergaben je Stunde des Tages (Index 0..=23) in Ortszeit.
pub fn plays_per_hour(since: i64) -> Result<Vec<u32>> {
    with(|c| {
        let mut stmt = c.prepare(
            "SELECT CAST(strftime('%H', played_at, 'unixepoch', 'localtime') AS INTEGER), COUNT(*)
             FROM plays WHERE counted = 1 AND played_at >= ?1 GROUP BY 1",
        )?;
        let mut hours = vec![0u32; 24];
        let rows = stmt.query_map([since], |r| Ok((r.get::<_, usize>(0)?, r.get::<_, u32>(1)?)))?;
        for row in rows {
            let (h, n) = row?;
            if h < 24 {
                hours[h] = n;
            }
        }
        Ok(hours)
    })
}

// ---------------------------------------------------------------------------
// Scrobble-Warteschlange
// ---------------------------------------------------------------------------

pub fn add_pending_scrobble(track_id: &str, time_ms: i64) -> Result<()> {
    with(|c| {
        c.execute(
            "INSERT INTO pending_scrobbles (track_id, time_ms) VALUES (?1, ?2)",
            params![track_id, time_ms],
        )?;
        Ok(())
    })
}

/// Älteste zuerst, damit der Server die Wiedergaben in der richtigen
/// Reihenfolge bekommt: (Zeilen-ID, Titel-ID, Zeit in ms).
pub fn pending_scrobbles(limit: u32) -> Result<Vec<(i64, String, i64)>> {
    with(|c| {
        let mut stmt =
            c.prepare("SELECT id, track_id, time_ms FROM pending_scrobbles ORDER BY id LIMIT ?1")?;
        let rows = stmt.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

pub fn delete_pending_scrobble(id: i64) -> Result<()> {
    with(|c| {
        c.execute("DELETE FROM pending_scrobbles WHERE id = ?1", [id])?;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Downloads (nur Metadaten)
// ---------------------------------------------------------------------------

pub fn save_download(track: &Track) -> Result<()> {
    with(|c| {
        c.execute(
            "INSERT INTO downloads (track_id, track_json, added_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(track_id) DO UPDATE SET track_json = excluded.track_json",
            params![track.id, serde_json::to_string(track)?, now_secs()],
        )?;
        Ok(())
    })
}

/// Entfernt einen Download – samt seinem gespeicherten Songtext (Roadmap
/// Punkt 9: „mit dem Download wieder löschen“). Beides in EINER Transaktion,
/// damit kein Songtext ohne Download liegen bleibt.
pub fn remove_download(track_id: &str) -> Result<()> {
    with(|c| remove_download_on(c, track_id))
}

fn remove_download_on(c: &Connection, track_id: &str) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM downloads WHERE track_id = ?1", [track_id])?;
    tx.execute("DELETE FROM lyrics WHERE track_id = ?1", [track_id])?;
    tx.commit()?;
    Ok(())
}

/// Ist der Titel heruntergeladen (bzw. vorgemerkt)?
pub fn is_downloaded(track_id: &str) -> Result<bool> {
    with(|c| {
        Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM downloads WHERE track_id = ?1)", [track_id], |r| {
            r.get(0)
        })?)
    })
}

// ---------------------------------------------------------------------------
// Songtexte heruntergeladener Titel (Schema v5)
// ---------------------------------------------------------------------------

/// Nach so vielen Sekunden wird ein „Server hat keinen Text“ erneut geprüft
/// (der Server kann inzwischen einen bekommen haben).
pub const LYRICS_RECHECK_SECS: i64 = 30 * 86_400;

/// Speichert den Songtext eines Titels; `None` = der Server hat keinen.
fn save_lyrics_on(c: &Connection, track_id: &str, lyrics: Option<&crate::api::models::Lyrics>, now: i64) -> Result<()> {
    let (found, synced, lines) = match lyrics {
        Some(l) if !l.lines.is_empty() => (true, l.synced, serde_json::to_string(&l.lines)?),
        _ => (false, false, "[]".to_owned()),
    };
    c.execute(
        "INSERT INTO lyrics (track_id, found, synced, lines_json, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(track_id) DO UPDATE SET found = excluded.found, synced = excluded.synced,
                                             lines_json = excluded.lines_json, fetched_at = excluded.fetched_at",
        params![track_id, found, synced, lines, now],
    )?;
    Ok(())
}

/// Gespeicherter Songtext: `None` = nie nachgesehen, `Some(None)` = der
/// Server hatte keinen, `Some(Some(..))` = Text da. Eine kaputte Zeile gilt
/// als „nie nachgesehen“ (wird dann neu geholt) statt als Fehler.
fn stored_lyrics_on(c: &Connection, track_id: &str) -> Result<Option<Option<crate::api::models::Lyrics>>> {
    let mut stmt = c.prepare("SELECT found, synced, lines_json FROM lyrics WHERE track_id = ?1")?;
    let mut rows = stmt.query([track_id])?;
    let Some(row) = rows.next()? else { return Ok(None) };
    let found: bool = row.get(0)?;
    if !found {
        return Ok(Some(None));
    }
    let synced: bool = row.get(1)?;
    let json: String = row.get(2)?;
    Ok(serde_json::from_str::<Vec<crate::api::models::LyricLine>>(&json)
        .ok()
        .map(|lines| Some(crate::api::models::Lyrics { synced, lines })))
}

/// Heruntergeladene Titel, deren Songtext noch fehlt (nie nachgesehen) oder
/// deren „kein Text“ älter als [`LYRICS_RECHECK_SECS`] ist. Älteste Downloads
/// zuerst, damit ein abgebrochenes Nachholen beim nächsten Mal weitermacht.
fn downloads_missing_lyrics_on(c: &Connection, now: i64) -> Result<Vec<String>> {
    let mut stmt = c.prepare(
        "SELECT d.track_id FROM downloads d LEFT JOIN lyrics l ON l.track_id = d.track_id
         WHERE l.track_id IS NULL OR (l.found = 0 AND l.fetched_at < ?1)
         ORDER BY d.added_at, d.rowid",
    )?;
    let rows = stmt.query_map([now - LYRICS_RECHECK_SECS], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Speichert den Songtext NUR, wenn der Titel (noch) heruntergeladen ist.
/// Prüfen und Schreiben passieren unter derselben Sperre der einen
/// Verbindung: Ein gleichzeitiges `remove_download` kann nicht dazwischen
/// kommen, es bleibt also nie ein Text ohne Download liegen.
/// Rückgabe: `true` = gespeichert.
pub fn save_lyrics_if_downloaded(track_id: &str, lyrics: Option<&crate::api::models::Lyrics>) -> Result<bool> {
    with(|c| {
        let downloaded: bool =
            c.query_row("SELECT EXISTS(SELECT 1 FROM downloads WHERE track_id = ?1)", [track_id], |r| r.get(0))?;
        if downloaded {
            save_lyrics_on(c, track_id, lyrics, now_secs())?;
        }
        Ok(downloaded)
    })
}

pub fn stored_lyrics(track_id: &str) -> Result<Option<Option<crate::api::models::Lyrics>>> {
    with(|c| stored_lyrics_on(c, track_id))
}

pub fn downloads_missing_lyrics() -> Result<Vec<String>> {
    with(|c| downloads_missing_lyrics_on(c, now_secs()))
}

// ---------------------------------------------------------------------------
// Shuffle und „Lange nicht gehört“
// ---------------------------------------------------------------------------

/// Letzte Wiedergabe je Titel seit `since` (alle Wiedergaben ab 30 s, nicht
/// nur gezählte: Auch ein halb gehörter Titel ist „kürzlich gehört“).
pub fn last_played_since(since: i64) -> Result<std::collections::HashMap<String, i64>> {
    with(|c| {
        let mut stmt =
            c.prepare("SELECT track_id, MAX(played_at) FROM plays WHERE played_at >= ?1 GROUP BY track_id")?;
        let rows = stmt.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })
}

/// Hörverlauf je Album (nur gezählte Wiedergaben, wie die Statistik) für
/// „Lange nicht gehört“, dazu der Zeitpunkt der ersten Wiedergabe überhaupt.
/// Die Auswahl selbst trifft `core::forgotten` (dort getestet).
pub fn album_history() -> Result<(Vec<crate::core::forgotten::AlbumHistory>, Option<i64>)> {
    with(album_history_on)
}

pub(crate) fn album_history_on(c: &Connection) -> Result<(Vec<crate::core::forgotten::AlbumHistory>, Option<i64>)> {
    let first: Option<i64> =
        c.query_row("SELECT MIN(played_at) FROM plays WHERE counted = 1", [], |r| r.get(0))?;
    // Tage in UTC gezählt (played_at / 86400): Es geht nur darum, ob an
    // MEHREREN Tagen gehört wurde, nicht um den genauen Kalendertag.
    let mut stmt = c.prepare(
        "SELECT album_id, MAX(album), MAX(artist), MAX(artist_id), MAX(cover_art_id),
                COUNT(*), COUNT(DISTINCT played_at / 86400), MAX(played_at)
         FROM plays
         WHERE counted = 1 AND album_id IS NOT NULL AND album_id != ''
         GROUP BY album_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(crate::core::forgotten::AlbumHistory {
            album_id: r.get(0)?,
            name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            artist: r.get(2)?,
            artist_id: r.get(3)?,
            cover_art_id: r.get(4)?,
            plays: r.get(5)?,
            days: r.get(6)?,
            last_played: r.get(7)?,
        })
    })?;
    // Unlesbare Zeilen überspringen statt alles abzubrechen (wie beim Rückblick).
    Ok((rows.filter_map(|r| r.ok()).collect(), first))
}

/// Alle heruntergeladenen Titel, zuletzt hinzugefügte zuerst.
pub fn downloads() -> Result<Vec<Track>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT track_json FROM downloads ORDER BY added_at DESC, rowid DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(t) = serde_json::from_str::<Track>(&row?) {
                out.push(t);
            }
        }
        Ok(out)
    })
}

// ---------------------------------------------------------------------------
// Lokale Titel-Kopie und Smart-Playlists
// ---------------------------------------------------------------------------

/// Ersetzt die lokale Titel-Kopie in EINER Transaktion: Entweder ist danach
/// der komplette neue Stand da oder weiterhin der alte, nie ein halber.
pub fn replace_library(tracks: &[Track]) -> Result<()> {
    with(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM library", [])?;
        {
            // Vorbereitete Anweisung: SQLite muss das SQL nur einmal
            // übersetzen statt für jeden der vielen tausend Titel neu.
            let mut stmt =
                tx.prepare("INSERT OR REPLACE INTO library (track_id, track_json) VALUES (?1, ?2)")?;
            for t in tracks {
                stmt.execute(params![t.id, serde_json::to_string(t)?])?;
            }
        }
        // Offline gesetzte, noch nicht gesendete Bewertungen/Favoriten
        // gelten weiter (sonst "vergäße" die Kopie sie bis zum Senden).
        apply_pending_to_library_on(&tx)?;
        tx.commit()?;
        Ok(())
    })
}

pub fn library_tracks() -> Result<Vec<Track>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT track_json FROM library")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(t) = serde_json::from_str::<Track>(&row?) {
                out.push(t);
            }
        }
        Ok(out)
    })
}

pub fn library_count() -> Result<u32> {
    with(|c| Ok(c.query_row("SELECT COUNT(*) FROM library", [], |r| r.get(0))?))
}

/// Eigene Statistik je Titel: ID -> (Anzahl Wiedergaben, letzte Wiedergabe).
pub fn local_play_stats() -> Result<std::collections::HashMap<String, (u32, i64)>> {
    with(|c| {
        let mut stmt =
            c.prepare(
                "SELECT track_id, COUNT(*), MAX(played_at) FROM plays WHERE counted = 1
                 GROUP BY track_id",
            )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, (r.get::<_, u32>(1)?, r.get::<_, i64>(2)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn get_meta(key: &str) -> Result<Option<String>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = stmt.query([key])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    })
}

pub fn delete_meta(key: &str) -> Result<()> {
    with(|c| {
        c.execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    })
}

pub fn set_meta(key: &str, value: &str) -> Result<()> {
    with(|c| {
        c.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    })
}

pub fn smart_playlists() -> Result<Vec<crate::api::smart::SmartPlaylist>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT json FROM smart_playlists ORDER BY created_at")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(p) = serde_json::from_str(&row?) {
                out.push(p);
            }
        }
        Ok(out)
    })
}

pub fn save_smart_playlist(p: &crate::api::smart::SmartPlaylist) -> Result<()> {
    with(|c| {
        // Bei einer bestehenden Playlist bleibt `created_at` unverändert,
        // damit sie ihren Platz in der Liste behält.
        c.execute(
            "INSERT INTO smart_playlists (id, json, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
            params![p.id, serde_json::to_string(p)?, now_secs()],
        )?;
        Ok(())
    })
}

pub fn delete_smart_playlist(id: &str) -> Result<()> {
    with(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM smart_playlists WHERE id = ?1", [id])?;
        // Ein Pin auf eine gelöschte Smart-Playlist führte ins Leere.
        tx.execute("DELETE FROM library_pins WHERE kind = 'smart' AND item_id = ?1", [id])?;
        renumber_pins(&tx)?;
        tx.commit()?;
        Ok(())
    })
}

pub fn set_playlist_pinned(id: &str, name: &str, pinned: bool) -> Result<()> {
    with(|c| {
        if pinned {
            c.execute(
                "INSERT INTO pinned_playlists (id, name) VALUES (?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name",
                params![id, name],
            )?;
        } else {
            c.execute("DELETE FROM pinned_playlists WHERE id = ?1", [id])?;
        }
        Ok(())
    })
}

pub fn pinned_playlists() -> Result<Vec<(String, String)>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT id, name FROM pinned_playlists ORDER BY name")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

// ---------------------------------------------------------------------------
// Anpinnen in der Bibliothek (Schema v4)
//
// Jede Funktion gibt es zweimal: `…_on(conn)` macht die Arbeit und ist mit
// einer eigenen Test-Datenbank prüfbar; die öffentliche Fassung nimmt die
// App-Verbindung. So brauchen die Tests nicht die globale Sperre.
// ---------------------------------------------------------------------------

/// Höchstens so viele Einträge lassen sich anpinnen (Vorgabe der Roadmap:
/// Die angepinnten sollen auf einen Blick erfassbar bleiben).
pub const MAX_PINS: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct PinRow {
    pub kind: String,
    pub item_id: String,
    pub name: String,
    pub cover_art_id: Option<String>,
    pub position: i64,
}

fn pins_on(c: &Connection) -> Result<Vec<PinRow>> {
    let mut stmt = c.prepare(
        "SELECT kind, item_id, name, cover_art_id, position FROM library_pins ORDER BY position, created_at",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(PinRow {
            kind: r.get(0)?,
            item_id: r.get(1)?,
            name: r.get(2)?,
            cover_art_id: r.get(3)?,
            position: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Pinnt an. Neue Einträge kommen nach oben (Position 0); ist der Eintrag
/// schon angepinnt, werden nur Name und Cover aufgefrischt.
fn pin_add_on(c: &Connection, kind: &str, id: &str, name: &str, cover: Option<&str>) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_pins WHERE kind = ?1 AND item_id = ?2)",
        params![kind, id],
        |r| r.get(0),
    )?;
    if exists {
        tx.execute(
            "UPDATE library_pins SET name = ?3, cover_art_id = ?4 WHERE kind = ?1 AND item_id = ?2",
            params![kind, id, name, cover],
        )?;
    } else {
        let count: i64 = tx.query_row("SELECT COUNT(*) FROM library_pins", [], |r| r.get(0))?;
        if count as usize >= MAX_PINS {
            return Err(anyhow!("Es lassen sich höchstens {MAX_PINS} Einträge anpinnen"));
        }
        tx.execute("UPDATE library_pins SET position = position + 1", [])?;
        tx.execute(
            "INSERT INTO library_pins (kind, item_id, name, cover_art_id, position, created_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            params![kind, id, name, cover, now_secs()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Nummeriert die Positionen lückenlos 0, 1, 2 … in der jetzigen Folge.
fn renumber_pins(c: &Connection) -> Result<()> {
    let keys: Vec<(String, String)> = pins_on(c)?.into_iter().map(|p| (p.kind, p.item_id)).collect();
    for (i, (kind, id)) in keys.iter().enumerate() {
        c.execute(
            "UPDATE library_pins SET position = ?3 WHERE kind = ?1 AND item_id = ?2",
            params![kind, id, i as i64],
        )?;
    }
    Ok(())
}

fn pin_remove_on(c: &Connection, kind: &str, id: &str) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM library_pins WHERE kind = ?1 AND item_id = ?2", params![kind, id])?;
    renumber_pins(&tx)?;
    tx.commit()?;
    Ok(())
}

/// Neue Reihenfolge. Die genannten Einträge kommen in dieser Folge nach
/// oben; nicht genannte behalten ihre Folge dahinter. Unbekannte werden
/// ignoriert. WARUM so tolerant? Die Oberfläche könnte einen veralteten
/// Stand schicken (z. B. inzwischen gelöster Pin); das soll nie scheitern.
fn pin_reorder_on(c: &Connection, order: &[(String, String)]) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    let current: Vec<(String, String)> = pins_on(&tx)?.into_iter().map(|p| (p.kind, p.item_id)).collect();
    let mut wanted: Vec<(String, String)> = order.iter().filter(|k| current.contains(k)).cloned().collect();
    wanted.dedup();
    let rest: Vec<(String, String)> = current.into_iter().filter(|k| !wanted.contains(k)).collect();
    for (i, (kind, id)) in wanted.iter().chain(rest.iter()).enumerate() {
        tx.execute(
            "UPDATE library_pins SET position = ?3 WHERE kind = ?1 AND item_id = ?2",
            params![kind, id, i as i64],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn pins() -> Result<Vec<PinRow>> {
    with(pins_on)
}

pub fn pin_add(kind: &str, id: &str, name: &str, cover: Option<&str>) -> Result<()> {
    with(|c| pin_add_on(c, kind, id, name, cover))
}

pub fn pin_remove(kind: &str, id: &str) -> Result<()> {
    with(|c| pin_remove_on(c, kind, id))
}

pub fn pin_reorder(order: &[(String, String)]) -> Result<()> {
    with(|c| pin_reorder_on(c, order))
}

// ---------------------------------------------------------------------------
// Playlist-Ordner (Schema v4)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    pub id: String,
    pub name: String,
}

fn clean_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("Bitte einen Namen eingeben"));
    }
    Ok(name)
}

fn folders_on(c: &Connection) -> Result<Vec<FolderRow>> {
    let mut stmt = c.prepare("SELECT id, name FROM playlist_folders ORDER BY position, created_at")?;
    let rows = stmt.query_map([], |r| Ok(FolderRow { id: r.get(0)?, name: r.get(1)? }))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// (Playlist-ID, Ordner-ID), geordnet nach Ordner und Position darin.
fn folder_items_on(c: &Connection) -> Result<Vec<(String, String)>> {
    let mut stmt = c.prepare(
        "SELECT i.playlist_id, i.folder_id FROM playlist_folder_items i
         JOIN playlist_folders f ON f.id = i.folder_id
         ORDER BY f.position, f.created_at, i.position",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn folder_create_on(c: &Connection, id: &str, name: &str) -> Result<()> {
    let name = clean_name(name)?;
    c.execute(
        "INSERT INTO playlist_folders (id, name, position, created_at)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_folders), ?3)",
        params![id, name, now_secs()],
    )?;
    Ok(())
}

fn folder_rename_on(c: &Connection, id: &str, name: &str) -> Result<()> {
    let name = clean_name(name)?;
    if c.execute("UPDATE playlist_folders SET name = ?2 WHERE id = ?1", params![id, name])? == 0 {
        return Err(anyhow!("Ordner nicht gefunden"));
    }
    Ok(())
}

/// Löscht NUR den Ordner und seine Zuordnungen. Die Playlists selbst liegen
/// am Server und bleiben unberührt; sie erscheinen danach wieder lose.
fn folder_delete_on(c: &Connection, id: &str) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM playlist_folder_items WHERE folder_id = ?1", [id])?;
    tx.execute("DELETE FROM playlist_folders WHERE id = ?1", [id])?;
    tx.commit()?;
    Ok(())
}

/// Legt Playlists in einen Ordner (ans Ende) oder nimmt sie heraus (`None`).
fn folder_move_on(c: &Connection, playlist_ids: &[String], folder_id: Option<&str>) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    match folder_id {
        None => {
            for id in playlist_ids {
                tx.execute("DELETE FROM playlist_folder_items WHERE playlist_id = ?1", [id])?;
            }
        }
        Some(folder) => {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM playlist_folders WHERE id = ?1)",
                [folder],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(anyhow!("Ordner nicht gefunden"));
            }
            for id in playlist_ids {
                // Erst heraus (aus welchem Ordner auch immer), dann ans Ende.
                tx.execute("DELETE FROM playlist_folder_items WHERE playlist_id = ?1", [id])?;
                tx.execute(
                    "INSERT INTO playlist_folder_items (playlist_id, folder_id, position)
                     VALUES (?1, ?2, (SELECT COALESCE(MAX(position) + 1, 0)
                                      FROM playlist_folder_items WHERE folder_id = ?2))",
                    params![id, folder],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Eine Playlist wurde am Server gelöscht: aus Ordnern, Pins und den
/// "offline aktuell halten"-Vormerkungen nehmen.
fn forget_playlist_on(c: &Connection, id: &str) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    tx.execute("DELETE FROM playlist_folder_items WHERE playlist_id = ?1", [id])?;
    tx.execute("DELETE FROM library_pins WHERE kind = 'playlist' AND item_id = ?1", [id])?;
    tx.execute("DELETE FROM pinned_playlists WHERE id = ?1", [id])?;
    renumber_pins(&tx)?;
    tx.commit()?;
    Ok(())
}

/// Eine Playlist wurde umbenannt: Namen in Pins und Vormerkungen nachziehen.
fn rename_playlist_refs_on(c: &Connection, id: &str, name: &str) -> Result<()> {
    c.execute("UPDATE library_pins SET name = ?2 WHERE kind = 'playlist' AND item_id = ?1", params![id, name])?;
    c.execute("UPDATE pinned_playlists SET name = ?2 WHERE id = ?1", params![id, name])?;
    Ok(())
}

pub fn folders() -> Result<Vec<FolderRow>> {
    with(folders_on)
}

pub fn folder_items() -> Result<Vec<(String, String)>> {
    with(folder_items_on)
}

pub fn folder_create(id: &str, name: &str) -> Result<()> {
    with(|c| folder_create_on(c, id, name))
}

pub fn folder_rename(id: &str, name: &str) -> Result<()> {
    with(|c| folder_rename_on(c, id, name))
}

pub fn folder_delete(id: &str) -> Result<()> {
    with(|c| folder_delete_on(c, id))
}

pub fn folder_move(playlist_ids: &[String], folder_id: Option<&str>) -> Result<()> {
    with(|c| folder_move_on(c, playlist_ids, folder_id))
}

pub fn forget_playlist(id: &str) -> Result<()> {
    with(|c| forget_playlist_on(c, id))
}

pub fn rename_playlist_refs(id: &str, name: &str) -> Result<()> {
    with(|c| rename_playlist_refs_on(c, id, name))
}

// ---------------------------------------------------------------------------
// Offline gesetzte Bewertungen und Favoriten (Schema v4)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct PendingEditRow {
    pub id: i64,
    /// 'star' oder 'rating'
    pub action: String,
    /// 'track', 'album' oder 'artist'
    pub kind: String,
    pub item_id: String,
    pub value: i64,
    pub attempts: i64,
}

/// Merkt eine Änderung vor. Gibt es schon eine für dasselbe Ding, gilt nur
/// noch der neue Wert (und die Fehlversuche beginnen von vorn).
fn queue_edit_on(c: &Connection, action: &str, kind: &str, item_id: &str, value: i64) -> Result<()> {
    c.execute(
        "INSERT INTO pending_edits (action, kind, item_id, value, created_at, attempts)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)
         ON CONFLICT(action, kind, item_id) DO UPDATE SET
             value = excluded.value, created_at = excluded.created_at, attempts = 0",
        params![action, kind, item_id, value, now_secs()],
    )?;
    Ok(())
}

fn pending_edits_on(c: &Connection, limit: u32) -> Result<Vec<PendingEditRow>> {
    let mut stmt = c.prepare(
        "SELECT id, action, kind, item_id, value, attempts FROM pending_edits ORDER BY id LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        Ok(PendingEditRow {
            id: r.get(0)?,
            action: r.get(1)?,
            kind: r.get(2)?,
            item_id: r.get(3)?,
            value: r.get(4)?,
            attempts: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Löscht eine Vormerkung, aber NUR, wenn sie noch den gesendeten Wert hat.
/// WARUM? Während das Nachreichen einen alten Wert schickt, kann der Nutzer
/// (wieder offline) einen neuen vormerken; `queue_edit` ändert dabei dieselbe
/// Zeile. Ohne den Wertvergleich ginge die neue Änderung verloren.
fn delete_pending_edit_on(c: &Connection, id: i64, sent_value: i64) -> Result<()> {
    c.execute("DELETE FROM pending_edits WHERE id = ?1 AND value = ?2", params![id, sent_value])?;
    Ok(())
}

fn clear_pending_edit_on(c: &Connection, action: &str, kind: &str, item_id: &str) -> Result<()> {
    c.execute(
        "DELETE FROM pending_edits WHERE action = ?1 AND kind = ?2 AND item_id = ?3",
        params![action, kind, item_id],
    )?;
    Ok(())
}

/// Zählt einen abgelehnten Versuch und gibt die neue Zahl zurück.
fn bump_pending_edit_on(c: &Connection, id: i64) -> Result<i64> {
    c.execute("UPDATE pending_edits SET attempts = attempts + 1 WHERE id = ?1", [id])?;
    Ok(c.query_row("SELECT attempts FROM pending_edits WHERE id = ?1", [id], |r| r.get(0))?)
}

/// Trägt Favorit/Bewertung in die lokale Titel-Kopie ein, damit Smart-
/// Playlists (die nur auf dieser Kopie rechnen) sie sofort sehen – auch
/// offline und bevor der nächste Abgleich mit dem Server läuft.
/// `rating = Some(0)` entfernt die Bewertung (JSON `null`).
fn update_library_track_on(c: &Connection, id: &str, starred: Option<bool>, rating: Option<u32>) -> Result<()> {
    if let Some(s) = starred {
        // `json(?)` macht aus dem Text 'true'/'false' einen echten JSON-Wahrheitswert.
        c.execute(
            "UPDATE library SET track_json = json_set(track_json, '$.starred', json(?2))
             WHERE track_id = ?1 AND json_valid(track_json)",
            params![id, if s { "true" } else { "false" }],
        )?;
    }
    if let Some(r) = rating {
        let value: Option<u32> = (r > 0).then_some(r.min(5));
        c.execute(
            "UPDATE library SET track_json = json_set(track_json, '$.user_rating', ?2)
             WHERE track_id = ?1 AND json_valid(track_json)",
            params![id, value],
        )?;
    }
    Ok(())
}

/// Nach einem neuen Abgleich der Titel-Kopie: noch nicht gesendete Titel-
/// Änderungen wieder darüberlegen (sonst sähe es so aus, als wären sie weg).
pub(crate) fn apply_pending_to_library_on(c: &Connection) -> Result<()> {
    for row in pending_edits_on(c, u32::MAX)? {
        if row.kind != "track" {
            continue;
        }
        match row.action.as_str() {
            "star" => update_library_track_on(c, &row.item_id, Some(row.value != 0), None)?,
            "rating" => update_library_track_on(c, &row.item_id, None, Some(row.value.clamp(0, 5) as u32))?,
            _ => {}
        }
    }
    Ok(())
}

pub fn queue_edit(action: &str, kind: &str, item_id: &str, value: i64) -> Result<()> {
    with(|c| queue_edit_on(c, action, kind, item_id, value))
}

pub fn pending_edits(limit: u32) -> Result<Vec<PendingEditRow>> {
    with(|c| pending_edits_on(c, limit))
}

pub fn delete_pending_edit(id: i64, sent_value: i64) -> Result<()> {
    with(|c| delete_pending_edit_on(c, id, sent_value))
}

pub fn clear_pending_edit(action: &str, kind: &str, item_id: &str) -> Result<()> {
    with(|c| clear_pending_edit_on(c, action, kind, item_id))
}

pub fn bump_pending_edit(id: i64) -> Result<i64> {
    with(|c| bump_pending_edit_on(c, id))
}

pub fn update_library_track(id: &str, starred: Option<bool>, rating: Option<u32>) -> Result<()> {
    with(|c| update_library_track_on(c, id, starred, rating))
}

pub fn apply_pending_to_library() -> Result<()> {
    with(apply_pending_to_library_on)
}

// ---------------------------------------------------------------------------
// Jahresrückblick („Dein Jahr in Klang“)
// ---------------------------------------------------------------------------

/// Eine Wiedergabe, wie sie der Jahresrückblick braucht. ALLE Zeilen, auch
/// solche mit `counted = 0`; die 30-s-Regel prüft `core::wrapped` selbst
/// (dort ist sie getestet).
#[derive(Debug, Clone, Default)]
pub struct WrappedPlayRow {
    pub id: i64,
    pub track_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub cover_art_id: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i32>,
    pub played_at: i64,
    pub listened_secs: u32,
    pub track_json: String,
}

/// Wiedergaben mit `from <= played_at < to`, älteste zuerst. Bei gleichem
/// Zeitpunkt entscheidet die Zeilen-ID: So ist die Reihenfolge immer gleich,
/// und Gleichstände im Rückblick lösen sich jedes Mal gleich auf.
pub fn wrapped_plays(from: i64, to: i64) -> Result<Vec<WrappedPlayRow>> {
    with(|c| wrapped_plays_on(c, from, to))
}

fn wrapped_plays_on(c: &Connection, from: i64, to: i64) -> Result<Vec<WrappedPlayRow>> {
    let mut stmt = c.prepare(
        "SELECT id, track_id, title, artist, artist_id, album, album_id, cover_art_id,
                genre, year, played_at, listened_secs, track_json
         FROM plays WHERE played_at >= ?1 AND played_at < ?2
         ORDER BY played_at, id",
    )?;
    let rows = stmt.query_map(params![from, to], |r| {
        Ok(WrappedPlayRow {
            id: r.get(0)?,
            track_id: r.get(1)?,
            title: r.get(2)?,
            artist: r.get(3)?,
            artist_id: r.get(4)?,
            album: r.get(5)?,
            album_id: r.get(6)?,
            cover_art_id: r.get(7)?,
            genre: r.get(8)?,
            year: small_year(r.get_ref(9)?),
            played_at: r.get(10)?,
            listened_secs: r.get(11)?,
            track_json: r.get(12)?,
        })
    })?;
    // Eine Zeile, die sich nicht lesen lässt (z. B. Text in einer Zahlen-
    // spalte nach einem Fremd-Import), wird ÜBERSPRUNGEN statt den ganzen
    // Rückblick abzubrechen (Review R-001). Fehler der Abfrage selbst
    // (Datenbank zu, SQL falsch) brechen weiterhin ab – die kamen schon oben.
    Ok(rows.filter_map(|row| row.ok()).collect())
}

/// Liest ein Erscheinungsjahr sicher als kleine Zahl.
///
/// WARUM nicht einfach `r.get::<Option<i32>>`? Kaputte Tags kommen vor:
/// „20250101“ oder ein riesiger Wert passt nicht in `i32`, ein Text wie
/// „2001-05“ ist keine Zahl. `get` meldete dann einen Fehler, und eine
/// einzige solche Zeile brach den GANZEN Rückblick ab. Hier gilt: nur
/// 1..=9999 ist ein Jahr, alles andere „unbekannt“ (die Wiedergabe selbst
/// zählt weiter, nur ohne Jahr).
pub(crate) fn small_year(v: rusqlite::types::ValueRef<'_>) -> Option<i32> {
    use rusqlite::types::ValueRef;
    let year = match v {
        ValueRef::Integer(i) => i,
        // Text: nur eine reine Zahl ("1999", " 1999 ") zählt.
        ValueRef::Text(t) => std::str::from_utf8(t).ok()?.trim().parse::<i64>().ok()?,
        ValueRef::Real(f) if f.is_finite() && f.fract() == 0.0 => f as i64,
        _ => return None,
    };
    (1..=9999).contains(&year).then_some(year as i32)
}

/// Alle Künstlernamen, die VOR `before` gehört wurden (beliebig lang), und
/// ob es davor überhaupt Verlauf gibt. Grundlage für „neu entdeckt“.
///
/// Es zählen nur Wiedergaben ab [`crate::core::wrapped::MIN_SECS`] – dieselbe
/// 30-s-Regel wie im Rückblick selbst. Sonst machte ein 5-s-Anspielen im
/// Vorjahr einen Künstler „bekannt“, der im Rückblick als neu entdeckt
/// gelten müsste (Review R-001).
///
/// Kleinschreibung macht der Aufrufer in Rust: SQLites `lower()` kennt nur
/// ASCII, „Björk“ und „BJÖRK“ wären dort verschieden.
pub fn artists_before(before: i64) -> Result<(Vec<String>, bool)> {
    with(|c| artists_before_on(c, before))
}

fn artists_before_on(c: &Connection, before: i64) -> Result<(Vec<String>, bool)> {
    let min = crate::core::wrapped::MIN_SECS;
    let any: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM plays WHERE played_at < ?1 AND listened_secs >= ?2)",
        params![before, min],
        |r| r.get(0),
    )?;
    let mut stmt = c.prepare(
        "SELECT DISTINCT artist FROM plays
         WHERE played_at < ?1 AND listened_secs >= ?2 AND artist IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![before, min], |r| r.get::<_, String>(0))?;
    Ok((rows.collect::<rusqlite::Result<Vec<_>>>()?, any))
}

/// Frühester und spätester Zeitpunkt im Verlauf (Wiedergaben und Radio).
/// `None`, wenn noch nie etwas gehört wurde.
pub fn listening_time_range() -> Result<Option<(i64, i64)>> {
    with(|c| {
        let (min, max): (Option<i64>, Option<i64>) = c.query_row(
            "SELECT MIN(t), MAX(t) FROM (
                 SELECT played_at AS t FROM plays
                 UNION ALL
                 SELECT listened_at AS t FROM radio_listens)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(min.zip(max))
    })
}

/// Gibt es Wiedergaben (ab 30 s, wie im Rückblick) oder Radio-Hörzeit mit
/// `from <= t < to`? Nur kurz angespielte Titel machen ein Jahr nicht
/// auswählbar – der Rückblick wäre sonst leer (Review R-001).
pub fn has_listening_between(from: i64, to: i64) -> Result<bool> {
    with(|c| has_listening_between_on(c, from, to))
}

fn has_listening_between_on(c: &Connection, from: i64, to: i64) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM plays
                       WHERE played_at >= ?1 AND played_at < ?2 AND listened_secs >= ?3)
             OR EXISTS(SELECT 1 FROM radio_listens WHERE listened_at >= ?1 AND listened_at < ?2)",
        params![from, to, crate::core::wrapped::MIN_SECS],
        |r| r.get(0),
    )?)
}

/// Ein gemessener Radio-Abschnitt.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RadioListenRow {
    pub station_id: String,
    pub station_name: Option<String>,
    pub secs: u32,
    pub listened_at: i64,
}

/// Hörzeit eines Senders speichern. Wird später von der Radio-Funktion
/// (Wiedergabe-Dienst) aufgerufen; bis dahin nutzen es Tests und Testdaten.
pub fn record_radio_listen(row: &RadioListenRow) -> Result<()> {
    with(|c| insert_radio_listen(c, row))
}

fn insert_radio_listen(c: &Connection, row: &RadioListenRow) -> Result<()> {
    c.execute(
        "INSERT INTO radio_listens (station_id, station_name, secs, listened_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![row.station_id, row.station_name, row.secs, row.listened_at],
    )?;
    Ok(())
}

/// Radio-Abschnitte mit `from <= listened_at < to`, älteste zuerst.
pub fn radio_listens(from: i64, to: i64) -> Result<Vec<RadioListenRow>> {
    with(|c| {
        let mut stmt = c.prepare(
            "SELECT station_id, station_name, secs, listened_at FROM radio_listens
             WHERE listened_at >= ?1 AND listened_at < ?2 ORDER BY listened_at, id",
        )?;
        let rows = stmt.query_map(params![from, to], |r| {
            Ok(RadioListenRow {
                station_id: r.get(0)?,
                station_name: r.get(1)?,
                secs: r.get(2)?,
                listened_at: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Gespeicherter Rückblick eines Jahres (JSON), falls vorhanden.
pub fn year_review(year: i32) -> Result<Option<String>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT json FROM year_reviews WHERE year = ?1")?;
        let mut rows = stmt.query([year])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    })
}

/// Speichert (oder ersetzt) den Rückblick eines Jahres.
pub fn save_year_review(year: i32, json: &str) -> Result<()> {
    with(|c| {
        c.execute(
            "INSERT INTO year_reviews (year, json, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(year) DO UPDATE SET json = excluded.json,
                                             created_at = excluded.created_at",
            params![year, json, now_secs()],
        )?;
        Ok(())
    })
}

/// Jahre, für die ein Rückblick gespeichert ist.
pub fn year_review_years() -> Result<Vec<i32>> {
    with(|c| {
        let mut stmt = c.prepare("SELECT year FROM year_reviews ORDER BY year DESC")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

// ---------------------------------------------------------------------------
// Testdaten für den Jahresrückblick (nur Debug-Werkzeug)
// ---------------------------------------------------------------------------

/// Unter diesem Schlüssel merkt sich `meta`, welche Zeilen Testdaten sind:
/// "erste_play_id,letzte_play_id,erste_radio_id,letzte_radio_id,zeitpunkt".
///
/// WARUM kein Merker-Feld in `plays`? Eine Spalte nur für ein Debug-Werkzeug
/// würde jede echte Zeile mitschleppen. Testdaten werden in EINER
/// Transaktion geschrieben, ihre IDs liegen also lückenlos hintereinander.
pub(crate) const TEST_DATA_KEY: &str = "wrapped_test_data";

/// Schreibt Testdaten in einer Transaktion. Liefert die Zahl der Zeilen.
/// Vorher evtl. vorhandene Testdaten werden zuerst entfernt.
pub fn insert_test_listening(
    plays: &[(Track, u32, i64, bool)],
    radio: &[RadioListenRow],
) -> Result<u32> {
    clear_test_listening()?;
    with(|c| {
        let tx = c.unchecked_transaction()?;
        let mut ids = [0i64; 4];
        for (i, (track, secs, at, counted)) in plays.iter().enumerate() {
            insert_play(&tx, track, *secs, *at, *counted)?;
            let id = tx.last_insert_rowid();
            if i == 0 {
                ids[0] = id;
            }
            ids[1] = id;
        }
        for (i, row) in radio.iter().enumerate() {
            insert_radio_listen(&tx, row)?;
            let id = tx.last_insert_rowid();
            if i == 0 {
                ids[2] = id;
            }
            ids[3] = id;
        }
        let marker = format!("{},{},{},{},{}", ids[0], ids[1], ids[2], ids[3], now_secs());
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![TEST_DATA_KEY, marker],
        )?;
        tx.commit()?;
        Ok((plays.len() + radio.len()) as u32)
    })
}

/// Entfernt die zuletzt erzeugten Testdaten samt der Rückblicke, die seit
/// dem Erzeugen gespeichert wurden (sie wären aus Testdaten gerechnet).
/// Liefert die Zahl der entfernten Zeilen; 0, wenn es keine gab.
pub fn clear_test_listening() -> Result<u32> {
    let Some(marker) = get_meta(TEST_DATA_KEY)? else { return Ok(0) };
    let n: Vec<i64> = marker.split(',').filter_map(|p| p.parse().ok()).collect();
    with(|c| {
        let tx = c.unchecked_transaction()?;
        let mut removed = 0usize;
        if n.len() == 5 {
            // ID 0 heißt "keine Zeilen dieser Art" (SQLite vergibt ab 1).
            if n[0] > 0 {
                removed += tx.execute("DELETE FROM plays WHERE id BETWEEN ?1 AND ?2", params![n[0], n[1]])?;
            }
            if n[2] > 0 {
                removed += tx.execute(
                    "DELETE FROM radio_listens WHERE id BETWEEN ?1 AND ?2",
                    params![n[2], n[3]],
                )?;
            }
            tx.execute("DELETE FROM year_reviews WHERE created_at >= ?1", [n[4]])?;
        }
        tx.execute("DELETE FROM meta WHERE key = ?1", [TEST_DATA_KEY])?;
        tx.commit()?;
        Ok(removed as u32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, artist: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Titel {id}"),
            artist: Some(artist.into()),
            ..Default::default()
        }
    }

    /// Alle DB-Tests in EINER Funktion: Sie teilen sich die globale
    /// Verbindung und würden sich sonst gegenseitig stören, weil `cargo test`
    /// Tests parallel ausführt.
    #[test]
    fn history_stats_scrobbles_and_downloads() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        open_in_memory().unwrap();

        record_play(&t("1", "A"), 200, 1_000, true).unwrap();
        record_play(&t("1", "A"), 100, 2_000, true).unwrap();
        record_play(&t("2", "B"), 50, 3_000, true).unwrap();
        // Ab v3: Wiedergabe über 30 s, aber unter der Scrobble-Regel. Sie
        // darf in KEINER bisherigen Auswertung auftauchen.
        record_play(&t("3", "C"), 40, 4_000, false).unwrap();

        // Neueste zuerst; Titel 3 (counted = 0) fehlt.
        let recent = recent_plays(10).unwrap();
        assert_eq!(recent[0].0.id, "2");
        assert_eq!(recent.len(), 3);
        assert_eq!(top(TopBy::Artist, 0, 10).unwrap().len(), 2);
        assert_eq!(plays_per_hour(0).unwrap().iter().sum::<u32>(), 3);
        assert_eq!(plays_per_day(0).unwrap().iter().map(|d| d.1).sum::<u32>(), 3);
        assert!(!local_play_stats().unwrap().contains_key("3"));
        // Der Rückblick sieht dagegen alle vier.
        assert_eq!(wrapped_plays(0, 10_000).unwrap().len(), 4);

        // Titel 1 wurde zweimal gehört -> steht oben.
        let top_tracks = top(TopBy::Track, 0, 10).unwrap();
        assert_eq!(top_tracks[0].name, "Titel 1");
        assert_eq!(top_tracks[0].plays, 2);
        assert_eq!(top_tracks[0].listened_secs, 300);

        // Zeitfilter: ab 2500 zählt nur noch der letzte Eintrag.
        assert_eq!(totals(2_500).unwrap(), (1, 50));
        assert_eq!(top(TopBy::Artist, 0, 10).unwrap()[0].name, "A");

        add_pending_scrobble("1", 111).unwrap();
        add_pending_scrobble("2", 222).unwrap();
        let pending = pending_scrobbles(10).unwrap();
        assert_eq!(pending.len(), 2);
        delete_pending_scrobble(pending[0].0).unwrap();
        assert_eq!(pending_scrobbles(10).unwrap()[0].1, "2");

        save_download(&t("9", "Z")).unwrap();
        save_download(&t("9", "Z")).unwrap(); // doppelt speichern = kein Duplikat
        assert_eq!(downloads().unwrap().len(), 1);
        remove_download("9").unwrap();
        assert!(downloads().unwrap().is_empty());

        // Lokale Titel-Kopie: Ersetzen wirft den alten Stand komplett weg.
        replace_library(&[t("1", "A"), t("2", "B")]).unwrap();
        replace_library(&[t("3", "C")]).unwrap();
        assert_eq!(library_count().unwrap(), 1);
        assert_eq!(library_tracks().unwrap()[0].id, "3");

        // Eigene Statistik: Titel 1 wurde oben zweimal gehört, zuletzt bei 2000.
        assert_eq!(local_play_stats().unwrap()["1"], (2, 2_000));

        set_meta("k", "a").unwrap();
        set_meta("k", "b").unwrap();
        assert_eq!(get_meta("k").unwrap().as_deref(), Some("b"));
        assert_eq!(get_meta("fehlt").unwrap(), None);
        delete_meta("k").unwrap();
        assert_eq!(get_meta("k").unwrap(), None);

        let p = crate::api::smart::SmartPlaylist {
            id: "sp1".into(),
            name: "Test".into(),
            ..Default::default()
        };
        save_smart_playlist(&p).unwrap();
        save_smart_playlist(&p).unwrap(); // erneut speichern = kein Duplikat
        assert_eq!(smart_playlists().unwrap().len(), 1);
        delete_smart_playlist("sp1").unwrap();
        assert!(smart_playlists().unwrap().is_empty());

        set_playlist_pinned("pl1", "Mix", true).unwrap();
        assert_eq!(pinned_playlists().unwrap(), [("pl1".to_owned(), "Mix".to_owned())]);
        set_playlist_pinned("pl1", "Mix", false).unwrap();
        assert!(pinned_playlists().unwrap().is_empty());

        // ---------------- ab v3: Radio, Rückblicke, Testdaten ----------------
        let radio = RadioListenRow {
            station_id: "r1".into(),
            station_name: Some("Sender".into()),
            secs: 600,
            listened_at: 5_000,
        };
        record_radio_listen(&radio).unwrap();
        assert_eq!(radio_listens(0, 5_000).unwrap(), []); // Ende ist exklusiv
        assert_eq!(radio_listens(5_000, 5_001).unwrap(), [radio.clone()]);
        assert_eq!(listening_time_range().unwrap(), Some((1_000, 5_000)));
        assert!(has_listening_between(4_500, 5_500).unwrap()); // nur Radio
        assert!(!has_listening_between(6_000, 7_000).unwrap());

        let (artists, any) = artists_before(2_500).unwrap();
        assert!(any);
        assert_eq!(artists, ["A"]);
        assert!(!artists_before(1_000).unwrap().1);

        assert_eq!(year_review(2025).unwrap(), None);
        save_year_review(2025, "{\"a\":1}").unwrap();
        save_year_review(2025, "{\"a\":2}").unwrap(); // ersetzt, kein Duplikat
        assert_eq!(year_review(2025).unwrap().as_deref(), Some("{\"a\":2}"));
        assert_eq!(year_review_years().unwrap(), [2025]);

        // Testdaten: schreiben, zählen, restlos wieder entfernen. Echte
        // Zeilen (oben) bleiben; Rückblicke, die seit dem Erzeugen gespeichert
        // wurden, verschwinden mit (sie wären aus Testdaten gerechnet).
        let before = wrapped_plays(0, i64::MAX).unwrap().len();
        let n = insert_test_listening(
            &[(t("x", "X"), 100, 9_000, true), (t("y", "Y"), 35, 9_100, false)],
            std::slice::from_ref(&radio),
        )
        .unwrap();
        assert_eq!(n, 3);
        assert_eq!(wrapped_plays(0, i64::MAX).unwrap().len(), before + 2);
        // Ein zweites Erzeugen ersetzt die alten Testdaten statt sie zu verdoppeln.
        insert_test_listening(&[(t("x", "X"), 100, 9_000, true)], &[]).unwrap();
        assert_eq!(wrapped_plays(0, i64::MAX).unwrap().len(), before + 1);
        assert_eq!(radio_listens(0, i64::MAX).unwrap().len(), 1);
        save_year_review(2024, "{}").unwrap(); // "aus Testdaten gerechnet"
        assert_eq!(clear_test_listening().unwrap(), 1);
        assert_eq!(wrapped_plays(0, i64::MAX).unwrap().len(), before);
        assert_eq!(year_review(2024).unwrap(), None);
        assert_eq!(clear_test_listening().unwrap(), 0); // nichts mehr da
    }

    /// Der Weg, den ein Gerät beim Update nimmt: echte v2-Datenbank mit
    /// Daten wie von der alten App, dann Migration auf v3.
    #[test]
    fn migration_v2_to_v3_keeps_and_backfills_data() {
        let conn = Connection::open_in_memory().unwrap();
        migrate_to(&conn, 2).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 2);

        // So hat v2 geschrieben (ohne counted/genre/year).
        let insert = |id: i64, json: &str| {
            conn.execute(
                "INSERT INTO plays (id, track_id, title, artist, played_at, listened_secs, track_json)
                 VALUES (?1, 't', 'T', 'A', 100, 200, ?2)",
                params![id, json],
            )
            .unwrap();
        };
        insert(1, r#"{"id":"t","title":"T","genre":"Jazz","year":1959}"#);
        insert(2, r#"{"id":"t","title":"T","genre":"  ","year":0}"#); // leer/0 = unbekannt
        insert(3, r#"{"id":"t","title":"T"}"#); // Felder fehlen
        insert(4, "kein JSON"); // darf die Migration NICHT abbrechen
        insert(5, r#"{"id":"t","title":"T","genre":" Rock ","year":"2001"}"#);
        conn.execute(
            "INSERT INTO pending_scrobbles (track_id, time_ms) VALUES ('t', 1)",
            [],
        )
        .unwrap();

        migrate_to(&conn, 3).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 3);

        let rows: Vec<(i64, i64, Option<String>, Option<i64>)> = conn
            .prepare("SELECT id, counted, genre, year FROM plays ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            [
                (1, 1, Some("Jazz".to_owned()), Some(1959)),
                (2, 1, None, None),
                (3, 1, None, None),
                (4, 1, None, None),
                (5, 1, Some("Rock".to_owned()), Some(2001)),
            ]
        );
        // Andere Tabellen bleiben unberührt, die neuen sind da und leer.
        let pending: i64 =
            conn.query_row("SELECT COUNT(*) FROM pending_scrobbles", [], |r| r.get(0)).unwrap();
        assert_eq!(pending, 1);
        for table in ["radio_listens", "year_reviews"] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table}");
        }
        // Die migrierten Zeilen sind für den Rückblick lesbar.
        assert_eq!(wrapped_plays_on(&conn, 0, 1_000).unwrap().len(), 5);

        // Ein zweiter Start migriert nichts doppelt.
        migrate_to(&conn, 3).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 3);
    }

    /// Update-Weg v3 -> v4: echte v3-Datenbank mit Daten wie von der
    /// vorigen App-Version, dann Migration. Alte Daten bleiben unverändert,
    /// die neuen Tabellen sind da und leer, ein zweiter Lauf tut nichts.
    #[test]
    fn migration_v3_to_v4_adds_tables_and_keeps_data() {
        let conn = Connection::open_in_memory().unwrap();
        migrate_to(&conn, 3).unwrap();
        insert_play(&conn, &t("1", "A"), 200, 1_000, true).unwrap();
        conn.execute("INSERT INTO pinned_playlists (id, name) VALUES ('pl', 'Mix')", []).unwrap();
        conn.execute("INSERT INTO library (track_id, track_json) VALUES ('1', '{\"id\":\"1\",\"title\":\"T\"}')", [])
            .unwrap();
        conn.execute("INSERT INTO year_reviews (year, json, created_at) VALUES (2025, '{}', 1)", []).unwrap();

        migrate_to(&conn, 4).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 4);
        for (table, n) in [
            ("plays", 1),
            ("pinned_playlists", 1),
            ("library", 1),
            ("year_reviews", 1),
            ("library_pins", 0),
            ("playlist_folders", 0),
            ("playlist_folder_items", 0),
            ("pending_edits", 0),
        ] {
            let count: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(count, n, "{table}");
        }
        // Die neuen Tabellen sind benutzbar.
        pin_add_on(&conn, "album", "a1", "Album", None).unwrap();
        assert_eq!(pins_on(&conn).unwrap().len(), 1);

        migrate_to(&conn, 4).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 4);
        assert_eq!(pins_on(&conn).unwrap().len(), 1, "zweiter Lauf darf nichts löschen");
    }

    /// Update-Weg v4 -> v5: echte v4-Datenbank mit Daten, dann Migration.
    /// Alles bleibt, die Songtext-Tabelle ist neu und leer, ein zweiter Lauf
    /// tut nichts.
    #[test]
    fn migration_v4_to_v5_adds_lyrics_and_keeps_data() {
        let conn = Connection::open_in_memory().unwrap();
        migrate_to(&conn, 4).unwrap();
        insert_play(&conn, &t("1", "A"), 200, 1_000, true).unwrap();
        conn.execute("INSERT INTO downloads (track_id, track_json, added_at) VALUES ('1', '{}', 5)", []).unwrap();
        pin_add_on(&conn, "album", "a1", "Album", None).unwrap();
        queue_edit_on(&conn, "star", "track", "1", 1).unwrap();

        migrate(&conn).unwrap();
        let v: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v, 5);
        for (table, n) in [("plays", 1), ("downloads", 1), ("library_pins", 1), ("pending_edits", 1), ("lyrics", 0)] {
            let count: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(count, n, "{table}");
        }
        // Die neue Tabelle ist benutzbar.
        save_lyrics_on(&conn, "1", None, 10).unwrap();
        assert_eq!(stored_lyrics_on(&conn, "1").unwrap(), Some(None));
        migrate(&conn).unwrap();
        assert_eq!(stored_lyrics_on(&conn, "1").unwrap(), Some(None), "zweiter Lauf löscht nichts");
    }

    fn fresh() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn
    }

    fn pin_ids(c: &Connection) -> Vec<String> {
        pins_on(c).unwrap().into_iter().map(|p| format!("{}:{}", p.kind, p.item_id)).collect()
    }

    #[test]
    fn pins_order_limit_and_reorder() {
        let c = fresh();
        pin_add_on(&c, "album", "a", "A", None).unwrap();
        pin_add_on(&c, "artist", "r", "R", Some("cov")).unwrap();
        // Neue Pins kommen nach oben.
        assert_eq!(pin_ids(&c), ["artist:r", "album:a"]);
        // Erneutes Anpinnen ändert nur Name/Cover, nicht die Reihenfolge.
        pin_add_on(&c, "album", "a", "A neu", None).unwrap();
        assert_eq!(pin_ids(&c), ["artist:r", "album:a"]);
        assert_eq!(pins_on(&c).unwrap()[1].name, "A neu");

        // Grenze: höchstens MAX_PINS.
        for i in 2..MAX_PINS {
            pin_add_on(&c, "playlist", &format!("p{i}"), "P", None).unwrap();
        }
        assert_eq!(pins_on(&c).unwrap().len(), MAX_PINS);
        assert!(pin_add_on(&c, "playlist", "zuviel", "P", None).is_err());

        // Lösen schließt die Lücke.
        pin_remove_on(&c, "playlist", "p2").unwrap();
        let positions: Vec<i64> = pins_on(&c).unwrap().iter().map(|p| p.position).collect();
        assert_eq!(positions, (0..(MAX_PINS as i64 - 1)).collect::<Vec<_>>());

        // Neue Reihenfolge: genannte zuerst, der Rest behält seine Folge.
        pin_reorder_on(&c, &[("album".into(), "a".into()), ("artist".into(), "r".into())]).unwrap();
        let ids = pin_ids(&c);
        assert_eq!(&ids[..2], ["album:a", "artist:r"]);
        assert_eq!(ids.len(), MAX_PINS - 1);
        // Unbekannte Einträge in der Reihenfolge werden ignoriert.
        pin_reorder_on(&c, &[("album".into(), "gibtsnicht".into())]).unwrap();
        assert_eq!(pin_ids(&c), ids);
    }

    #[test]
    fn folders_keep_playlists_when_deleted() {
        let c = fresh();
        folder_create_on(&c, "f1", "Sport").unwrap();
        folder_create_on(&c, "f2", "Ruhe").unwrap();
        assert!(folder_create_on(&c, "f3", "   ").is_err(), "leerer Name");
        folder_rename_on(&c, "f1", "Training").unwrap();
        assert!(folder_rename_on(&c, "fehlt", "X").is_err());
        assert_eq!(
            folders_on(&c).unwrap().iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["Training", "Ruhe"]
        );

        folder_move_on(&c, &["p1".into(), "p2".into()], Some("f1")).unwrap();
        folder_move_on(&c, &["p3".into()], Some("f2")).unwrap();
        // Eine Playlist liegt in höchstens einem Ordner: Verschieben statt kopieren.
        folder_move_on(&c, &["p2".into()], Some("f2")).unwrap();
        let items = folder_items_on(&c).unwrap();
        assert_eq!(
            items,
            [("p1".to_owned(), "f1".to_owned()), ("p3".to_owned(), "f2".to_owned()), ("p2".to_owned(), "f2".to_owned())]
        );
        assert!(folder_move_on(&c, &["p9".into()], Some("fehlt")).is_err());

        // Herausnehmen.
        folder_move_on(&c, &["p3".into()], None).unwrap();
        // Ordner löschen: Zuordnungen weg, Playlists (am Server) unberührt.
        folder_delete_on(&c, "f2").unwrap();
        assert_eq!(folder_items_on(&c).unwrap(), [("p1".to_owned(), "f1".to_owned())]);
        assert_eq!(folders_on(&c).unwrap().len(), 1);

        // Eine gelöschte Playlist verschwindet aus Ordnern, Pins und Vormerkungen.
        pin_add_on(&c, "playlist", "p1", "P1", None).unwrap();
        c.execute("INSERT INTO pinned_playlists (id, name) VALUES ('p1', 'P1')", []).unwrap();
        rename_playlist_refs_on(&c, "p1", "Neu").unwrap();
        assert_eq!(pins_on(&c).unwrap()[0].name, "Neu");
        forget_playlist_on(&c, "p1").unwrap();
        assert!(folder_items_on(&c).unwrap().is_empty());
        assert!(pins_on(&c).unwrap().is_empty());
        let n: i64 = c.query_row("SELECT COUNT(*) FROM pinned_playlists", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn pending_edits_keep_only_the_latest_value() {
        let c = fresh();
        queue_edit_on(&c, "star", "track", "t1", 1).unwrap();
        queue_edit_on(&c, "rating", "track", "t1", 4).unwrap();
        // Offline nochmal umgeschaltet: ersetzt, keine zweite Zeile.
        queue_edit_on(&c, "star", "track", "t1", 0).unwrap();
        let rows = pending_edits_on(&c, 10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].action.as_str(), rows[0].value), ("star", 0));
        assert_eq!((rows[1].action.as_str(), rows[1].value), ("rating", 4));

        // Fehlversuche zählen; ein neuer Wert setzt den Zähler zurück.
        assert_eq!(bump_pending_edit_on(&c, rows[1].id).unwrap(), 1);
        assert_eq!(bump_pending_edit_on(&c, rows[1].id).unwrap(), 2);
        queue_edit_on(&c, "rating", "track", "t1", 5).unwrap();
        assert_eq!(pending_edits_on(&c, 10).unwrap()[1].attempts, 0);

        clear_pending_edit_on(&c, "star", "track", "t1").unwrap();
        // Gesendet wurde noch die 4, vorgemerkt ist inzwischen die 5: bleibt.
        delete_pending_edit_on(&c, rows[1].id, 4).unwrap();
        assert_eq!(pending_edits_on(&c, 10).unwrap().len(), 1);
        delete_pending_edit_on(&c, rows[1].id, 5).unwrap();
        assert!(pending_edits_on(&c, 10).unwrap().is_empty());
    }

    /// Regression R-001: Die 30-s-Regel gilt auch für „neu entdeckt“ und
    /// für die Frage, ob ein Jahr Verlauf hat.
    #[test]
    fn review_helpers_follow_the_30_second_rule() {
        let c = fresh();
        // Vorjahr: A nur 5 s angespielt, B richtig gehört (genau 30 = über 30 000 ms).
        insert_play(&c, &t("1", "A"), 5, 100, false).unwrap();
        insert_play(&c, &t("2", "B"), 30, 200, false).unwrap();
        let (artists, any) = artists_before_on(&c, 1_000).unwrap();
        assert_eq!(artists, ["B"], "A wurde nur angespielt und gilt nicht als bekannt");
        assert!(any);
        // Vor 150 gibt es nur das 5-s-Anspielen: zählt nicht als Verlauf.
        assert!(!artists_before_on(&c, 150).unwrap().1);

        // Ein Jahr nur mit kurzen Anspielern ist nicht „mit Verlauf“.
        insert_play(&c, &t("3", "C"), 12, 5_000, true).unwrap();
        assert!(!has_listening_between_on(&c, 4_000, 6_000).unwrap());
        insert_play(&c, &t("4", "C"), 31, 5_500, false).unwrap();
        assert!(has_listening_between_on(&c, 4_000, 6_000).unwrap());
    }

    /// Regression R-001: Ein kaputtes Jahr (zu groß, Text, Kommazahl) darf
    /// den Rückblick nicht abbrechen; eine unlesbare Zeile wird übersprungen.
    #[test]
    fn broken_years_do_not_abort_the_review() {
        let c = fresh();
        insert_play(&c, &t("ok", "A"), 100, 10, true).unwrap();
        let raw = |id: &str, year: &str, secs: &str| {
            c.execute(
                &format!(
                    "INSERT INTO plays (track_id, title, played_at, listened_secs, track_json, year)
                     VALUES ('{id}', 'T', 20, {secs}, '{{}}', {year})"
                ),
                [],
            )
            .unwrap();
        };
        raw("gross", "99999999999", "100"); // passt nicht in i32
        raw("text", "'2001-05'", "100"); // keine reine Zahl
        raw("textzahl", "' 1999 '", "100"); // Zahl als Text: wird gelesen
        raw("negativ", "-5", "100");
        raw("kaputt", "1990", "'viel'"); // Dauer unlesbar -> Zeile fällt weg
        let rows = wrapped_plays_on(&c, 0, 1_000).unwrap();
        let got: Vec<(&str, Option<i32>)> = rows.iter().map(|r| (r.track_id.as_str(), r.year)).collect();
        assert_eq!(
            got,
            [("ok", None), ("gross", None), ("text", None), ("textzahl", Some(1999)), ("negativ", None)]
        );
    }

    /// Regression R-001: Die Halbe-Länge-Regel entscheidet auf Millisekunden.
    #[test]
    fn scrobble_rule_uses_milliseconds() {
        // Genau die Hälfte in ms: zählt. Auf Sekunden gekürzt (99 von 199)
        // hätte es nicht gezählt.
        assert!(counts_as_scrobble_ms(99_999, Some(199_998)));
        assert!(!counts_as_scrobble_ms(99_998, Some(199_998)));
        assert!(!counts_as_scrobble(99, Some(199)), "so wäre es mit Abschneiden gewesen");
        assert!(counts_as_scrobble_ms(240_000, None));
        assert!(!counts_as_scrobble_ms(239_999, Some(0)));
        assert!(!counts_as_scrobble_ms(0, Some(0)));
    }

    /// Roadmap Punkt 9: Songtext speichern (mit Zeitstempeln), wieder lesen,
    /// „kein Text“ merken, fehlende finden, mit dem Download löschen.
    #[test]
    fn lyrics_are_stored_found_and_removed_with_the_download() {
        use crate::api::models::{LyricLine, Lyrics};
        let c = fresh();
        for (id, at) in [("d1", 10), ("d2", 20), ("d3", 30)] {
            c.execute(
                "INSERT INTO downloads (track_id, track_json, added_at) VALUES (?1, '{}', ?2)",
                params![id, at],
            )
            .unwrap();
        }
        let now = 1_000_000_000;
        // Anfangs fehlen alle, älteste zuerst.
        assert_eq!(downloads_missing_lyrics_on(&c, now).unwrap(), ["d1", "d2", "d3"]);

        let synced = Lyrics {
            synced: true,
            lines: vec![
                LyricLine { start_ms: Some(0), text: "Eins".into() },
                LyricLine { start_ms: Some(12_345), text: "Zwei".into() },
            ],
        };
        save_lyrics_on(&c, "d1", Some(&synced), now).unwrap();
        save_lyrics_on(&c, "d2", None, now).unwrap(); // Server hat keinen
        // Leerer Text zählt wie „keiner“.
        save_lyrics_on(&c, "d3", Some(&Lyrics::default()), now).unwrap();
        assert_eq!(stored_lyrics_on(&c, "d1").unwrap(), Some(Some(synced.clone())), "Zeitstempel bleiben");
        assert_eq!(stored_lyrics_on(&c, "d2").unwrap(), Some(None));
        assert_eq!(stored_lyrics_on(&c, "d3").unwrap(), Some(None));
        assert_eq!(stored_lyrics_on(&c, "nie").unwrap(), None);
        assert!(downloads_missing_lyrics_on(&c, now).unwrap().is_empty());
        // Nach 30 Tagen wird ein „kein Text“ erneut nachgesehen, ein Text nicht.
        assert_eq!(downloads_missing_lyrics_on(&c, now + LYRICS_RECHECK_SECS + 1).unwrap(), ["d2", "d3"]);

        // Kaputte Zeile = nie nachgesehen (wird neu geholt), kein Fehler.
        c.execute("UPDATE lyrics SET lines_json = 'kaputt' WHERE track_id = 'd1'", []).unwrap();
        assert_eq!(stored_lyrics_on(&c, "d1").unwrap(), None);

        // Mit dem Download verschwindet auch der Songtext.
        remove_download_on(&c, "d1").unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM lyrics WHERE track_id = 'd1'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        assert_eq!(downloads_missing_lyrics_on(&c, now).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn library_copy_follows_ratings_and_favorites() {
        let c = fresh();
        c.execute(
            "INSERT INTO library (track_id, track_json) VALUES ('t1', ?1), ('t2', 'kaputt')",
            [serde_json::to_string(&t("t1", "A")).unwrap()],
        )
        .unwrap();
        update_library_track_on(&c, "t1", Some(true), Some(4)).unwrap();
        // Kaputte Zeilen dürfen nichts abbrechen lassen.
        update_library_track_on(&c, "t2", Some(true), Some(4)).unwrap();
        let read = |c: &Connection| -> Track {
            let json: String =
                c.query_row("SELECT track_json FROM library WHERE track_id = 't1'", [], |r| r.get(0)).unwrap();
            serde_json::from_str(&json).unwrap()
        };
        let tr = read(&c);
        assert!(tr.starred);
        assert_eq!(tr.user_rating, Some(4));
        // 0 = Bewertung entfernt.
        update_library_track_on(&c, "t1", None, Some(0)).unwrap();
        assert_eq!(read(&c).user_rating, None);
        assert!(read(&c).starred, "nicht genanntes Feld bleibt");

        // Nach einem neuen Abgleich werden noch nicht gesendete Änderungen
        // wieder darübergelegt (Smart-Playlists sehen sie weiter).
        queue_edit_on(&c, "rating", "track", "t1", 2).unwrap();
        queue_edit_on(&c, "rating", "album", "t1", 5).unwrap(); // Alben stehen nicht in der Kopie
        apply_pending_to_library_on(&c).unwrap();
        assert_eq!(read(&c).user_rating, Some(2));
    }
}
