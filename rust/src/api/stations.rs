//! Radiosender (Internet-Radio) aus Navidrome: Schnittstelle für Dart und für
//! den Android-Dienst (Roadmap Punkt 2b).
//!
//! NICHT verwechseln mit `api::radio` – dort ist „Radio“ das Titel-Radio
//! (ähnliche Titel als Warteschlange).
//!
//! # Zwischenspeicher
//! Die Senderliste liegt zusätzlich lokal (Tabelle `meta`, keine neue
//! Tabelle). Daraus zeigt die App offline die Sender ausgegraut, und der
//! Wiedergabe-Dienst findet zu einer Sender-ID die Adresse, auch wenn die
//! Oberfläche nie lief. Der Speicher gehört zu genau einem Server und Konto.
//!
//! # Warteschlange
//! Ein Sender kommt NIE in die Warteschlange. Beim Senderstart bleibt sie
//! samt Position unverändert gespeichert; Autoplay, Scrobbling, Titel-Statistik
//! und das Speichern am Server pausieren so lange.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::api::library;
use crate::api::models::Station;
use crate::core::stations::{self, Probe};
use crate::core::{db, runtime};

/// Präfix der Media-IDs von Sendern (`station:<id>`), auch im Inhaltsbaum.
pub(crate) const MEDIA_PREFIX: &str = "station:";

const CACHE_KEY: &str = "stations.cache";

/// Was die Oberfläche über die Sender wissen muss.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StationList {
    /// `false` = der Server kann keine Sender (Bereich ausblenden).
    pub supported: bool,
    /// Darf dieses Konto anlegen, ändern und löschen (Admin)?
    pub can_edit: bool,
    pub stations: Vec<Station>,
}

#[derive(Serialize, Deserialize)]
struct Cache {
    /// Server + Konto, zu dem die Liste gehört.
    account: String,
    list: StationList,
}

/// Gehörte Zeit eines Senders im gewählten Zeitraum.
#[derive(Debug, Clone)]
pub struct StationListenTime {
    pub station_id: String,
    pub name: String,
    pub secs: u32,
}

/// Ergebnis von Anlegen/Ändern/Löschen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationWrite {
    Done,
    /// Der Server erlaubt das nur Admin-Konten.
    NotAllowed,
}

/// Ergebnis der Prüfung einer Stream-Adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StationCheck {
    Playable,
    Unreachable,
    NotAudio,
    InvalidUrl,
}

fn account() -> Option<String> {
    library::client().ok()?.station_cache_key()
}

fn store(account: &str, list: &StationList) {
    let cache = Cache { account: account.to_owned(), list: list.clone() };
    if let Ok(json) = serde_json::to_string(&cache) {
        let _ = db::set_meta(CACHE_KEY, &json);
    }
}

/// Zwischengespeicherte Liste, nur wenn sie zu `account` gehört.
fn load(account: &str) -> Option<StationList> {
    let json = db::get_meta(CACHE_KEY).ok().flatten()?;
    let cache: Cache = serde_json::from_str(&json).ok()?;
    (cache.account == account).then_some(cache.list)
}

/// Zuletzt bekannte Liste ohne Netzzugriff (für den Start und offline).
pub fn cached_stations() -> StationList {
    account().and_then(|a| load(&a)).unwrap_or_default()
}

/// Holt Liste und Rechte vom Server und merkt sie sich. Wird nur bei
/// Ereignissen aufgerufen (Bibliothek öffnen, Ziehen, Netz zurück,
/// Auto-Inhaltsbaum), nie per Zeitgeber.
pub fn refresh_stations() -> Result<StationList> {
    let client = library::client()?;
    // Jellyfin, Emby, Plex: gar nicht erst fragen.
    let Some(account) = client.station_cache_key() else { return Ok(StationList::default()) };
    let list = runtime::block_on_net(async {
        Ok(match client.radio_stations().await? {
            Some(stations) => StationList {
                supported: true,
                can_edit: client.can_manage_stations().await,
                stations,
            },
            None => StationList::default(),
        })
    })?;
    store(&account, &list);
    Ok(list)
}

/// Erkennt die Ablehnung „nur Admins“: Subsonic-Fehler 50, bei manchen
/// Navidrome-Versionen nur als Text.
fn is_not_allowed(message: &str) -> bool {
    let lower = message.to_lowercase();
    message.starts_with("Serverfehler 50") || lower.contains("permission denied") || lower.contains("not authorized")
}

fn write_result(r: Result<()>) -> Result<StationWrite> {
    match r {
        Ok(()) => Ok(StationWrite::Done),
        Err(e) if is_not_allowed(&e.to_string()) => Ok(StationWrite::NotAllowed),
        Err(e) => Err(e),
    }
}

/// Legt einen Sender am Server an (`id` = `None`) oder ändert ihn.
pub fn save_station(
    id: Option<String>,
    name: String,
    stream_url: String,
    home_page_url: Option<String>,
) -> Result<StationWrite> {
    let name = name.trim();
    let stream_url = stream_url.trim();
    let home = home_page_url.as_deref().map(str::trim).unwrap_or_default();
    if name.is_empty() {
        bail!("Der Name fehlt");
    }
    if stations::parse_http_url(stream_url).is_none() {
        bail!("Die Stream-Adresse muss mit http:// oder https:// beginnen");
    }
    let client = library::client()?;
    write_result(runtime::block_on_net(client.save_radio_station(id.as_deref(), name, stream_url, home)))
}

/// Löscht einen Sender am Server. Die gesammelte Hörzeit bleibt erhalten
/// (Statistik und Jahresrückblick).
pub fn delete_station(id: String) -> Result<StationWrite> {
    let client = library::client()?;
    write_result(runtime::block_on_net(client.delete_radio_station(&id)))
}

/// „Spielt die Adresse?“ – vor dem Speichern.
pub fn check_station_url(url: String) -> StationCheck {
    match runtime::block_on(stations::probe_stream(&url)) {
        Probe::Playable => StationCheck::Playable,
        Probe::Unreachable => StationCheck::Unreachable,
        Probe::NotAudio => StationCheck::NotAudio,
        Probe::InvalidUrl => StationCheck::InvalidUrl,
    }
}

/// Hörzeit je Sender mit `from <= Zeitpunkt < to`, meistgehört zuerst.
fn listen_times_between(from: i64, to: i64) -> Result<Vec<StationListenTime>> {
    Ok(stations::totals_by_station(&db::radio_listens(from, to)?)
        .into_iter()
        .map(|t| StationListenTime { station_id: t.station_id, name: t.name, secs: t.secs })
        .collect())
}

/// Hörzeit je Sender der letzten `days` Tage; `None` = gesamter Verlauf
/// (dieselben Zeiträume wie die Titel-Statistik).
pub fn station_listen_times(days: Option<u32>) -> Result<Vec<StationListenTime>> {
    let from = days.map(|d| db::now_secs() - i64::from(d) * 86_400).unwrap_or(0);
    listen_times_between(from, i64::MAX)
}

/// „x min“ bzw. „x h y min“ (siehe `core::stations`). `sync`: reine Rechnung.
#[flutter_rust_bridge::frb(sync)]
pub fn format_listen_time(secs: u32) -> String {
    stations::format_listen_time(secs)
}

// ---------------------------------------------------------------------------
// Für den Android-Dienst (über JNI, ohne Flutter)
// ---------------------------------------------------------------------------

/// Sender zu einer ID: erst aus dem Zwischenspeicher, sonst frisch vom Server.
fn station(id: &str) -> Option<Station> {
    let find = |list: StationList| list.stations.into_iter().find(|s| s.id == id);
    find(cached_stations()).or_else(|| find(refresh_stations().ok()?))
}

/// Sender für den Inhaltsbaum (Android Auto): frisch, bei Netzfehlern aus dem
/// Zwischenspeicher. Ohne Anmeldung oder Unterstützung leer.
pub(crate) fn browse_stations() -> Vec<Station> {
    if library::is_offline() {
        return cached_stations().stations;
    }
    refresh_stations().unwrap_or_else(|_| cached_stations()).stations
}

/// Aufgelöste Abspiel-Adresse als JSON (`{"url":…,"hls":…}`).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn station_stream_json(id: &str) -> Option<String> {
    let s = station(id)?;
    let resolved = runtime::block_on(stations::resolve_stream(&s.stream_url)).ok()?;
    serde_json::to_string(&resolved).ok()
}

/// „Spiele diesen Sender“ aus dem Inhaltsbaum: dasselbe JSON-Format wie eine
/// Warteschlange, aber mit genau einem Live-Eintrag. Die gespeicherte
/// Warteschlange wird nicht angefasst.
pub(crate) fn station_play_json(id: &str) -> Option<String> {
    let s = station(id)?;
    Some(
        serde_json::json!({
            "index": 0,
            "positionMs": 0,
            "items": [{
                "entryId": format!("{MEDIA_PREFIX}{}", s.id),
                "stationId": s.id,
                "title": s.name,
            }],
        })
        .to_string(),
    )
}

/// Speichert einen gehörten Abschnitt. `ended_at_ms` = Wanduhr am Ende.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn record_listen(station_id: &str, name: &str, secs: i64, ended_at_ms: i64) {
    let secs = u32::try_from(secs).unwrap_or(0);
    if station_id.is_empty() || secs == 0 {
        return;
    }
    let _ = db::record_radio_listen(&db::RadioListenRow {
        station_id: station_id.to_owned(),
        station_name: (!name.trim().is_empty()).then(|| name.trim().to_owned()),
        secs,
        listened_at: crate::api::stats::played_at_secs(ended_at_ms, db::now_secs()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_times_are_summed_per_period() {
        let _db = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        let now = db::now_secs();
        let day = 86_400;
        record_listen("a", "Alpha", 600, (now - 400 * day) * 1000);
        record_listen("a", "Alpha", 300, (now - 10 * day) * 1000);
        record_listen("b", "Beta", 120, (now - day) * 1000);
        record_listen("b", "Beta", 0, now * 1000); // nichts gehört: keine Zeile
        record_listen("", "?", 50, now * 1000); // ohne ID: keine Zeile

        let sums = |days| -> Vec<(String, u32)> {
            station_listen_times(days).unwrap().into_iter().map(|t| (t.station_id, t.secs)).collect()
        };
        assert_eq!(sums(Some(28)), [("a".to_owned(), 300), ("b".to_owned(), 120)]);
        assert_eq!(sums(Some(5)), [("b".to_owned(), 120)]);
        assert_eq!(sums(None), [("a".to_owned(), 900), ("b".to_owned(), 120)]);
        assert_eq!(db::radio_listens(0, i64::MAX).unwrap().len(), 3);
        // Radio zählt nie in die Titel-Statistik.
        assert_eq!(db::totals(0).unwrap(), (0, 0));
    }

    #[test]
    fn admin_rejection_is_recognised() {
        assert!(is_not_allowed("Serverfehler 50: User is not authorized for the given operation"));
        assert!(is_not_allowed("Serverfehler 0: permission denied"));
        assert!(!is_not_allowed("Serverfehler 70: not found"));
        assert!(!is_not_allowed("Server nicht erreichbar"));
    }

    #[test]
    fn cache_belongs_to_one_account() {
        let _db = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        let list = StationList {
            supported: true,
            can_edit: false,
            stations: vec![Station { id: "1".into(), name: "N".into(), ..Default::default() }],
        };
        store("https://a|me", &list);
        assert_eq!(load("https://a|me").unwrap().stations.len(), 1);
        assert!(load("https://b|me").is_none());
    }
}
