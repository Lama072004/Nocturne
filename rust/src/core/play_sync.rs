//! „Auf anderem Gerät weiterhören“ – die Regeln, ohne Netz und Datenbank.
//!
//! Subsonic-Server (Navidrome, Gonic …) speichern je Nutzer EINE
//! Warteschlange: `savePlayQueue` (Titel-IDs, laufender Titel, Position) und
//! `getPlayQueue` (dasselbe plus `changed` = wann und `changedBy` = welcher
//! Client). Nocturne nutzt das so (docs/ROADMAP.md, Punkt 3):
//!
//!  - Speichern bei Pause, Titelwechsel und beim Verlassen der App –
//!    NIE per Zeitgeber (Akku). Siehe `api::play_sync::save_from_service`.
//!  - Beim Öffnen fragt die App „Auf anderem Gerät weiterhören?“, aber NUR,
//!    wenn der Stand am Server (a) von einem ANDEREN Gerät stammt und
//!    (b) neuer ist als das, was hier zuletzt passiert ist. Nie ungefragt
//!    überschreiben.
//!
//! WARUM ein eigener Client-Name je Gerät? `changedBy` ist bei Navidrome der
//! Client-Name (`c`). Hieße jedes Gerät nur „Nocturne“, sähe die App ihre
//! eigenen Speicherungen nicht als eigene – und könnte zwei Geräte nicht
//! auseinanderhalten. Der Name enthält deshalb den Gerätenamen (für die
//! Frage „vom Pixel 7 weiterhören?“) und eine zufällige Kurzkennung (zwei
//! gleiche Telefone sind trotzdem verschieden).

use crate::core::queue::PlayQueue;
use crate::server::RemotePlayQueue;

/// So viele Titel sendet die App höchstens. Navidrome nimmt mehr, aber die
/// Anfrage soll klein bleiben (sie läuft u. a. beim Verlassen der App).
pub const MAX_SAVED: usize = 500;
/// Davon höchstens so viele schon gespielte (für „Zurück“ am anderen Gerät).
pub const MAX_HISTORY: usize = 50;

/// Spielraum für unterschiedliche Uhren (Server ↔ Telefon). Innerhalb davon
/// gilt der Server-Stand NICHT als neuer – lieber einmal nicht fragen als
/// bei jedem Start grundlos.
pub const CLOCK_SLACK_MS: i64 = 5_000;

/// Gleicher Titel und Position höchstens so weit auseinander = gleicher
/// Stand, keine Frage nötig.
pub const SAME_POSITION_MS: i64 = 10_000;

const PREFIX: &str = "Nocturne (";

/// Client-Name, der als `c` mitgeht: `Nocturne (Pixel 7 #a1b2)`.
/// Klammern im Gerätenamen werden entfernt, damit sich der Name beim Lesen
/// sicher wieder zerlegen lässt; leerer Gerätename → „Android“.
pub fn client_name(device: &str, short_id: &str) -> String {
    let clean: String = device.chars().filter(|c| !matches!(c, '(' | ')' | '#')).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = if clean.is_empty() { "Android".to_owned() } else { clean };
    format!("{PREFIX}{clean} #{short_id})")
}

/// Anzeigename für die Frage: aus `Nocturne (Pixel 7 #a1b2)` wird „Pixel 7“,
/// fremde Clients bleiben wie sie sind („Feishin“, „Substreamer“).
/// `None` (Server nennt keinen) → leerer Text, die Oberfläche sagt dann
/// „einem anderen Gerät“.
pub fn display_device(changed_by: Option<&str>) -> String {
    let Some(raw) = changed_by.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    if let Some(inner) = raw.strip_prefix(PREFIX).and_then(|r| r.strip_suffix(')')) {
        let name = match inner.rfind(" #") {
            Some(i) => &inner[..i],
            None => inner,
        };
        return name.trim().to_owned();
    }
    raw.to_owned()
}

/// Vergleichsschlüssel eines Client-Namens: bei Nocturne-Namen nur die
/// Kurzkennung („#a1b2“), sonst der ganze Name.
///
/// WARUM nicht der ganze Name? Der Gerätename kommt vom Android-Dienst bzw.
/// der Oberfläche; startet eins davon früher, steht kurz „Android“ statt
/// „Pixel 7“ im Namen. Die eigene Speicherung muss trotzdem als eigene
/// erkannt werden – sonst fragte die App das Gerät nach sich selbst.
pub fn client_key(name: &str) -> &str {
    let name = name.trim();
    if let Some(inner) = name.strip_prefix(PREFIX).and_then(|r| r.strip_suffix(')')) {
        if let Some(i) = inner.rfind(" #") {
            return &inner[i + 1..];
        }
    }
    name
}

/// Was die App über den eigenen Stand weiß.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalView<'a> {
    /// Eigener Client-Name (siehe [`client_name`]).
    pub own_client: &'a str,
    /// Wann hier zuletzt gehört/gespeichert wurde (Unix-ms), falls bekannt.
    pub last_local_ms: Option<i64>,
    /// `changed` des Server-Stands, den der Nutzer schon abgelehnt hat.
    pub dismissed_changed_ms: Option<i64>,
    /// Hier geladener Titel und Position (für „ist ohnehin derselbe Stand“).
    pub current_song: Option<&'a str>,
    pub position_ms: i64,
}

/// Soll die App „Auf anderem Gerät weiterhören?“ fragen?
pub fn should_offer(remote: &RemotePlayQueue, local: &LocalView) -> bool {
    if remote.tracks.is_empty() {
        return false;
    }
    // Eigene Speicherung → nichts anzubieten. Fehlt `changedBy`, kann es
    // nur ein anderer Client gewesen sein (Nocturne sendet ihn immer).
    if remote.changed_by.as_deref().map(client_key) == Some(client_key(local.own_client)) {
        return false;
    }
    // Ohne Zeitstempel lässt sich „neuer“ nicht beurteilen → nicht fragen
    // (lieber verpasst als falsch überschrieben).
    let Some(changed) = remote.changed_ms else { return false };
    if local.dismissed_changed_ms == Some(changed) {
        return false;
    }
    if let Some(last) = local.last_local_ms {
        if changed <= last + CLOCK_SLACK_MS {
            return false;
        }
    }
    // Läuft hier schon genau das (gleicher Titel, fast gleiche Stelle)?
    if let (Some(here), Some(there)) = (local.current_song, remote.current_id.as_deref()) {
        if here == there && (local.position_ms - remote.position_ms).abs() <= SAME_POSITION_MS {
            return false;
        }
    }
    true
}

/// Was an den Server geht.
#[derive(Debug, Clone, PartialEq)]
pub struct SavePayload {
    pub song_ids: Vec<String>,
    pub current: Option<String>,
    pub position_ms: i64,
}

/// Baut das Speicher-Abbild aus der Warteschlange. `entry_id` ist der Eintrag,
/// den der Dienst gerade spielt (Rusts `current` kann einen Schritt
/// hinterher sein); unbekannt → `current` der Warteschlange.
///
/// Begrenzt auf [`MAX_HISTORY`] gespielte + Rest bis [`MAX_SAVED`]. Leere
/// Warteschlange → `None` (nichts senden: Eine leere Server-Warteschlange
/// würde den Stand des anderen Geräts grundlos löschen).
pub fn build_payload(q: &PlayQueue, entry_id: Option<&str>, position_ms: i64) -> Option<SavePayload> {
    let (flat, cur) = q.flatten();
    if flat.is_empty() {
        return None;
    }
    let idx = entry_id
        .and_then(|id| flat.iter().position(|e| e.entry_id == id))
        .unwrap_or(cur)
        .min(flat.len() - 1);
    let start = idx.saturating_sub(MAX_HISTORY);
    let end = (start + MAX_SAVED).min(flat.len());
    let song_ids: Vec<String> = flat[start..end]
        .iter()
        .map(|e| e.track.id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    if song_ids.is_empty() {
        return None;
    }
    Some(SavePayload {
        song_ids,
        current: Some(flat[idx].track.id.clone()).filter(|id| !id.is_empty()),
        position_ms: position_ms.max(0),
    })
}

/// Index des laufenden Titels in der übernommenen Liste. Kennt der Server
/// den Titel nicht mehr (gelöscht), beginnt die Wiedergabe beim ersten.
pub fn adopt_index(remote: &RemotePlayQueue) -> usize {
    remote
        .current_id
        .as_deref()
        .and_then(|id| remote.tracks.iter().position(|t| t.id == id))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::Track;

    fn t(id: &str) -> Track {
        Track { id: id.into(), title: id.into(), ..Default::default() }
    }

    fn remote(by: Option<&str>, changed: Option<i64>) -> RemotePlayQueue {
        RemotePlayQueue {
            tracks: vec![t("a"), t("b")],
            current_id: Some("b".into()),
            position_ms: 60_000,
            changed_ms: changed,
            changed_by: by.map(Into::into),
        }
    }

    const ME: &str = "Nocturne (Pixel 7 #aaaa)";

    fn local() -> LocalView<'static> {
        LocalView { own_client: ME, last_local_ms: Some(1_000_000), ..Default::default() }
    }

    #[test]
    fn client_name_round_trip() {
        let n = client_name("Google Pixel (7) #1", "a1b2");
        assert_eq!(n, "Nocturne (Google Pixel 7 1 #a1b2)");
        assert_eq!(display_device(Some(&n)), "Google Pixel 7 1");
        assert_eq!(client_name("  ", "x"), "Nocturne (Android #x)");
        assert_eq!(display_device(Some("Feishin")), "Feishin");
        assert_eq!(display_device(None), "");
        assert_eq!(display_device(Some("  ")), "");
    }

    #[test]
    fn offer_only_newer_state_from_another_device() {
        // Anderes Gerät, deutlich neuer → fragen.
        assert!(should_offer(&remote(Some("Nocturne (Tablet #bbbb)"), Some(2_000_000)), &local()));
        // Fremder Client ohne Namen zählt als anderes Gerät.
        assert!(should_offer(&remote(None, Some(2_000_000)), &local()));
        // Eigene Speicherung → nie, auch wenn der Gerätename damals noch
        // „Android“ hieß (gleiche Kurzkennung).
        assert!(!should_offer(&remote(Some(ME), Some(9_000_000)), &local()));
        assert!(!should_offer(&remote(Some("Nocturne (Android #aaaa)"), Some(9_000_000)), &local()));
        assert_eq!(client_key(ME), "#aaaa");
        assert_eq!(client_key(" Feishin "), "Feishin");
        // Älter oder innerhalb des Uhren-Spielraums → nicht.
        assert!(!should_offer(&remote(Some("Feishin"), Some(900_000)), &local()));
        assert!(!should_offer(&remote(Some("Feishin"), Some(1_000_000 + CLOCK_SLACK_MS)), &local()));
        // Ohne Zeitstempel → nicht (nicht beurteilbar).
        assert!(!should_offer(&remote(Some("Feishin"), None), &local()));
        // Hier noch nie gehört → jeder fremde Stand ist neuer.
        let fresh = LocalView { own_client: ME, ..Default::default() };
        assert!(should_offer(&remote(Some("Feishin"), Some(5)), &fresh));
    }

    #[test]
    fn no_offer_for_empty_dismissed_or_same_state() {
        let mut empty = remote(Some("Feishin"), Some(2_000_000));
        empty.tracks.clear();
        assert!(!should_offer(&empty, &local()));

        let mut l = local();
        l.dismissed_changed_ms = Some(2_000_000);
        assert!(!should_offer(&remote(Some("Feishin"), Some(2_000_000)), &l), "abgelehnt bleibt abgelehnt");
        // Ein NOCH neuerer Stand wird wieder angeboten.
        assert!(should_offer(&remote(Some("Feishin"), Some(3_000_000)), &l));

        let mut l = local();
        l.current_song = Some("b");
        l.position_ms = 65_000;
        assert!(!should_offer(&remote(Some("Feishin"), Some(2_000_000)), &l), "läuft hier schon");
        l.position_ms = 200_000;
        assert!(should_offer(&remote(Some("Feishin"), Some(2_000_000)), &l));
    }

    #[test]
    fn payload_follows_playing_entry_and_is_bounded() {
        let mut q = PlayQueue::default();
        assert_eq!(build_payload(&q, None, 0), None, "leer → nichts senden");

        q.play_context(vec![t("a"), t("b"), t("c")], 0, None);
        q.add_to_queue(vec![t("x")]);
        let ids: Vec<String> = q.flatten().0.iter().map(|e| e.entry_id.clone()).collect();
        // Rust steht noch auf a, der Dienst spielt schon x.
        let p = build_payload(&q, Some(&ids[1]), -5).unwrap();
        assert_eq!(p.song_ids, ["a", "x", "b", "c"]);
        assert_eq!(p.current.as_deref(), Some("x"));
        assert_eq!(p.position_ms, 0, "negative Position wird 0");
        // Unbekannter Eintrag → Rusts current.
        assert_eq!(build_payload(&q, Some("weg"), 1).unwrap().current.as_deref(), Some("a"));

        // Sehr lange Warteschlange: höchstens 50 davor, insgesamt 500.
        let many: Vec<Track> = (0..1200).map(|i| t(&format!("s{i}"))).collect();
        let mut q = PlayQueue::default();
        q.play_context(many, 600, None);
        let p = build_payload(&q, None, 0).unwrap();
        assert_eq!(p.song_ids.len(), MAX_SAVED);
        assert_eq!(p.song_ids[0], "s550");
        assert_eq!(p.current.as_deref(), Some("s600"));
    }

    #[test]
    fn adopt_index_falls_back_to_first() {
        let r = remote(Some("x"), Some(1));
        assert_eq!(adopt_index(&r), 1);
        let mut gone = r.clone();
        gone.current_id = Some("gelöscht".into());
        assert_eq!(adopt_index(&gone), 0);
    }
}
