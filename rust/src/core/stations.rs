//! Radiosender (Internet-Radio): die Rechen- und Netzlogik ohne Dart-Brücke.
//!
//! NICHT verwechseln mit `api::radio` / `core::autoplay`: Dort geht es um das
//! „Titel-Radio“ (ähnliche Titel aus der eigenen Bibliothek). Hier geht es um
//! Live-Sender, die in Navidrome eingetragen sind (Roadmap Punkt 2b).
//!
//! Inhalt:
//!  * Stream-Adressen auflösen: Viele Sender geben statt des Streams eine
//!    kleine Wiedergabeliste an (`.m3u`, `.pls`). ExoPlayer kann diese nicht
//!    selbst öffnen. HLS (`.m3u8`) kann er, braucht aber den Hinweis „HLS“.
//!  * Adresse prüfen, bevor ein Sender gespeichert wird.
//!  * Hörzeit je Sender summieren und anzeigen („x h y min“).
//!
//! SICHERHEIT: Es werden nur `http`- und `https`-Adressen weitergegeben. Eine
//! Wiedergabeliste kommt von einem fremden Server; stünde darin `file://…`,
//! dürfte der Player niemals eine Datei vom Handy öffnen.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use url::Url;

use crate::core::db::RadioListenRow;

/// Eine Wiedergabeliste ist wenige hundert Byte groß. Die Grenze schützt davor,
/// versehentlich einen endlosen Stream in den Speicher zu lesen.
const MAX_PLAYLIST_BYTES: usize = 64 * 1024;

/// So viele ineinander verschachtelte Wiedergabelisten werden verfolgt
/// (Liste -> Liste -> Stream). Mehr ist praktisch immer eine Schleife.
const MAX_DEPTH: usize = 4;

/// Endungen, bei denen sicher Audio kommt: Dann braucht es keine Vorab-Anfrage.
const AUDIO_EXTENSIONS: [&str; 6] = [".mp3", ".aac", ".ogg", ".opus", ".flac", ".m4a"];

/// Fertig aufgelöste Stream-Adresse.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ResolvedStream {
    pub url: String,
    /// `true` = HLS; der Android-Player braucht dafür den passenden MIME-Typ.
    pub hls: bool,
}

/// Was eine Adresse bzw. Antwort vermutlich ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistKind {
    /// `.m3u`/`.m3u8` – ob HLS oder schlichte Liste, entscheidet der Inhalt.
    M3u,
    Pls,
    /// Keine Wiedergabeliste: der Stream selbst.
    None,
}

/// Nimmt nur `http`/`https` an (siehe Modul-Kommentar „Sicherheit“).
pub fn parse_http_url(input: &str) -> Option<Url> {
    let url = Url::parse(input.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

/// Art der Antwort anhand von Pfad-Endung und `Content-Type`.
pub fn playlist_kind(path: &str, content_type: Option<&str>) -> PlaylistKind {
    let mime = content_type
        .and_then(|c| c.split(';').next())
        .map(|c| c.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match mime.as_str() {
        "audio/x-scpls" | "application/pls+xml" | "audio/scpls" => return PlaylistKind::Pls,
        "audio/x-mpegurl" | "audio/mpegurl" | "application/x-mpegurl" | "application/mpegurl"
        | "application/vnd.apple.mpegurl" => return PlaylistKind::M3u,
        _ => {}
    }
    // Ein eindeutiger Audio-Typ gewinnt gegen eine irreführende Endung.
    if mime.starts_with("audio/") || mime == "application/ogg" {
        return PlaylistKind::None;
    }
    let path = path.to_ascii_lowercase();
    if path.ends_with(".pls") {
        PlaylistKind::Pls
    } else if path.ends_with(".m3u") || path.ends_with(".m3u8") {
        PlaylistKind::M3u
    } else {
        PlaylistKind::None
    }
}

/// HLS erkennt man an seinen eigenen Marken (`#EXT-X-…`). Eine schlichte
/// m3u-Liste hat höchstens `#EXTM3U` und `#EXTINF`.
pub fn is_hls_playlist(text: &str) -> bool {
    text.lines().any(|l| l.trim_start().starts_with("#EXT-X-"))
}

/// Löst einen Eintrag (auch relativ) gegen die Adresse der Liste auf.
fn join_entry(base: &Url, entry: &str) -> Option<String> {
    let joined = base.join(entry.trim()).ok()?;
    parse_http_url(joined.as_str()).map(String::from)
}

/// Alle Stream-Adressen einer m3u-Liste (Kommentare und Leerzeilen fallen weg).
pub fn parse_m3u(text: &str, base: &Url) -> Vec<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        // Eine HTML-Fehlerseite ist keine Liste: Zeilen mit „<“ gelten nicht,
        // sonst würden sie als relative Adresse „aufgelöst“.
        .filter(|l| !l.contains(['<', '>']))
        .filter_map(|l| join_entry(base, l))
        .collect()
}

/// Alle Stream-Adressen einer pls-Liste (`File1=…`, `File2=…`), nach Nummer.
pub fn parse_pls(text: &str, base: &Url) -> Vec<String> {
    let mut found: Vec<(u32, String)> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let key = key.trim().to_ascii_lowercase();
            let number = key.strip_prefix("file")?.parse::<u32>().ok()?;
            Some((number, join_entry(base, value)?))
        })
        .collect();
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, u)| u).collect()
}

fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(12))
        .user_agent("Nocturne")
        .build()?)
}

fn content_type(resp: &reqwest::Response) -> Option<String> {
    resp.headers().get(reqwest::header::CONTENT_TYPE)?.to_str().ok().map(str::to_owned)
}

/// Liest höchstens [`MAX_PLAYLIST_BYTES`] einer Antwort als Text.
async fn read_limited(mut resp: reqwest::Response) -> Result<String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_PLAYLIST_BYTES {
            bail!("Die Wiedergabeliste ist unerwartet groß");
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Macht aus der Adresse eines Senders die Adresse, die der Player öffnet.
///
/// Netzfehler bei einer Adresse, die NICHT nach Wiedergabeliste aussieht,
/// sind kein Fehler: Dann bekommt der Player sie unverändert. Er ist bei
/// alten Sendern („ICY 200 OK“) toleranter als diese Vorab-Anfrage und meldet
/// ein echtes Problem selbst.
pub async fn resolve_stream(input: &str) -> Result<ResolvedStream> {
    let mut url = parse_http_url(input).ok_or_else(|| anyhow!("Keine gültige Stream-Adresse"))?;
    let client = http_client()?;
    for _ in 0..MAX_DEPTH {
        let path = url.path().to_ascii_lowercase();
        if path.ends_with(".m3u8") {
            return Ok(ResolvedStream { url: url.into(), hls: true });
        }
        if AUDIO_EXTENSIONS.iter().any(|e| path.ends_with(e)) {
            return Ok(ResolvedStream { url: url.into(), hls: false });
        }
        let looks_like_list = playlist_kind(&path, None) != PlaylistKind::None;
        let direct = ResolvedStream { url: url.to_string(), hls: false };
        let resp = match client.get(url.clone()).send().await.and_then(|r| r.error_for_status()) {
            Ok(r) => r,
            Err(e) if looks_like_list => return Err(anyhow!("Wiedergabeliste nicht erreichbar: {}", e.without_url())),
            Err(_) => return Ok(direct),
        };
        let final_url = resp.url().clone();
        match playlist_kind(final_url.path(), content_type(&resp).as_deref()) {
            // Der Stream selbst: Die Antwort wird gleich verworfen (die
            // Verbindung schließt), geladen wird nichts.
            PlaylistKind::None => return Ok(direct),
            kind => {
                let text = read_limited(resp).await?;
                if is_hls_playlist(&text) {
                    return Ok(ResolvedStream { url: final_url.into(), hls: true });
                }
                let entries = if kind == PlaylistKind::Pls || text.trim_start().to_ascii_lowercase().starts_with("[playlist]") {
                    parse_pls(&text, &final_url)
                } else {
                    parse_m3u(&text, &final_url)
                };
                let first = entries.first().ok_or_else(|| anyhow!("Die Wiedergabeliste enthält keine Stream-Adresse"))?;
                url = parse_http_url(first).ok_or_else(|| anyhow!("Keine gültige Stream-Adresse"))?;
            }
        }
    }
    bail!("Zu viele verschachtelte Wiedergabelisten")
}

/// Ergebnis der Prüfung „spielt diese Adresse?“.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    Playable,
    Unreachable,
    /// Erreichbar, aber es kommt kein Audio (z. B. eine Webseite).
    NotAudio,
    InvalidUrl,
}

/// Passt der `Content-Type` zu einem Audio-Stream? Ohne Angabe: ja (alte
/// Sender-Software schickt oft keinen).
pub fn is_audio_type(content_type: Option<&str>) -> bool {
    let Some(mime) = content_type.and_then(|c| c.split(';').next()) else { return true };
    let mime = mime.trim().to_ascii_lowercase();
    mime.is_empty()
        || mime.starts_with("audio/")
        // AAC-Sender und HLS-Segmente melden sich oft als Video-Behälter.
        || mime.starts_with("video/")
        || mime == "application/ogg"
        || mime == "application/octet-stream"
}

/// Prüft eine Adresse vor dem Speichern: auflösen, öffnen und die ersten
/// Daten empfangen.
///
/// GRENZE: Das beweist, dass Daten vom Audio-Typ ankommen – nicht, dass das
/// Handy den Codec auch dekodieren kann. Probeweise abspielen würde die
/// laufende Wiedergabe unterbrechen.
pub async fn probe_stream(input: &str) -> Probe {
    if parse_http_url(input).is_none() {
        return Probe::InvalidUrl;
    }
    let Ok(resolved) = resolve_stream(input).await else { return Probe::Unreachable };
    let Ok(client) = http_client() else { return Probe::Unreachable };
    let Ok(resp) = client.get(&resolved.url).send().await.and_then(|r| r.error_for_status()) else {
        return Probe::Unreachable;
    };
    if resolved.hls {
        return match read_limited(resp).await {
            Ok(text) if text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") => Probe::Playable,
            _ => Probe::NotAudio,
        };
    }
    if !is_audio_type(content_type(&resp).as_deref()) {
        return Probe::NotAudio;
    }
    let mut resp = resp;
    match resp.chunk().await {
        Ok(Some(chunk)) if !chunk.is_empty() => Probe::Playable,
        _ => Probe::Unreachable,
    }
}

// ---------------------------------------------------------------------------
// Hörzeit
// ---------------------------------------------------------------------------

/// Summe der Hörzeit eines Senders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationTotal {
    pub station_id: String,
    /// Neuester bekannter Name (Sender können umbenannt werden).
    pub name: String,
    pub secs: u32,
}

/// Summiert Abschnitte je Sender; meistgehört zuerst, bei Gleichstand nach
/// Name. `rows` müssen älteste zuerst sortiert sein (so liefert sie
/// `db::radio_listens`), damit der neueste Name gewinnt.
pub fn totals_by_station(rows: &[RadioListenRow]) -> Vec<StationTotal> {
    let mut totals: Vec<StationTotal> = Vec::new();
    let mut index = std::collections::HashMap::new();
    for row in rows {
        let i = *index.entry(row.station_id.as_str()).or_insert_with(|| {
            totals.push(StationTotal { station_id: row.station_id.clone(), name: String::new(), secs: 0 });
            totals.len() - 1
        });
        totals[i].secs = totals[i].secs.saturating_add(row.secs);
        if let Some(name) = row.station_name.as_deref().filter(|n| !n.trim().is_empty()) {
            totals[i].name = name.to_owned();
        }
    }
    totals.sort_by(|a, b| b.secs.cmp(&a.secs).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    totals
}

/// „x min“ bzw. ab 60 Minuten „x h y min“. Angefangene Minuten werden
/// abgeschnitten; unter einer Minute „< 1 min“ statt eines falschen „0 min“.
/// Die Einheiten sind auf Deutsch und Englisch gleich.
pub fn format_listen_time(secs: u32) -> String {
    let minutes = secs / 60;
    match (secs, minutes / 60) {
        (0, _) => "0 min".to_owned(),
        (_, 0) if minutes == 0 => "< 1 min".to_owned(),
        (_, 0) => format!("{minutes} min"),
        (_, h) => format!("{h} h {} min", minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://radio.example/live/list.m3u").unwrap()
    }

    #[test]
    fn m3u_takes_streams_and_skips_comments() {
        let text = "\u{feff}#EXTM3U\r\n#EXTINF:-1,Sender\r\nhttp://a.example:8000/stream\r\n\r\nbackup.mp3\r\n";
        assert_eq!(
            parse_m3u(text, &base()),
            ["http://a.example:8000/stream", "https://radio.example/live/backup.mp3"]
        );
        assert!(!is_hls_playlist(text));
    }

    #[test]
    fn playlists_never_yield_local_files() {
        let text = "file:///data/data/x/geheim\ncontent://x/y\n<html>\n";
        assert!(parse_m3u(text, &base()).is_empty());
        assert!(parse_pls("[playlist]\nFile1=file:///etc/passwd\n", &base()).is_empty());
        assert!(parse_http_url("file:///x").is_none());
        assert!(parse_http_url("ftp://x/y").is_none());
        assert!(parse_http_url("  https://ok.example/s ").is_some());
    }

    #[test]
    fn pls_is_read_in_number_order() {
        let text = "[playlist]\nNumberOfEntries=2\nFile2=http://b.example/2\nTitle1=Eins\nfile1 = http://a.example/1\n";
        assert_eq!(parse_pls(text, &base()), ["http://a.example/1", "http://b.example/2"]);
    }

    #[test]
    fn hls_and_playlist_kinds_are_recognised() {
        assert!(is_hls_playlist("#EXTM3U\n#EXT-X-TARGETDURATION:6\nseg1.ts\n"));
        assert_eq!(playlist_kind("/a.pls", None), PlaylistKind::Pls);
        assert_eq!(playlist_kind("/a.M3U", Some("text/plain")), PlaylistKind::M3u);
        assert_eq!(playlist_kind("/listen", Some("audio/x-mpegurl; charset=utf-8")), PlaylistKind::M3u);
        assert_eq!(playlist_kind("/listen", Some("audio/x-scpls")), PlaylistKind::Pls);
        // „audio/mpeg“ ist ein MP3-Strom, auch wenn die Endung anderes sagt.
        assert_eq!(playlist_kind("/a.m3u", Some("audio/mpeg")), PlaylistKind::None);
        assert_eq!(playlist_kind("/stream", None), PlaylistKind::None);
        assert!(is_audio_type(None));
        assert!(is_audio_type(Some("audio/aacp")));
        assert!(!is_audio_type(Some("text/html; charset=utf-8")));
    }

    #[test]
    fn direct_audio_and_hls_urls_need_no_request() {
        let r = crate::core::runtime::block_on(resolve_stream("http://a.invalid/x.mp3")).unwrap();
        assert_eq!(r, ResolvedStream { url: "http://a.invalid/x.mp3".into(), hls: false });
        let r = crate::core::runtime::block_on(resolve_stream("https://a.invalid/x.m3u8?k=1")).unwrap();
        assert!(r.hls);
        assert!(crate::core::runtime::block_on(resolve_stream("file:///x")).is_err());
        assert_eq!(crate::core::runtime::block_on(probe_stream("kein-link")), Probe::InvalidUrl);
    }

    fn row(id: &str, name: Option<&str>, secs: u32, at: i64) -> RadioListenRow {
        RadioListenRow { station_id: id.into(), station_name: name.map(Into::into), secs, listened_at: at }
    }

    #[test]
    fn totals_sum_per_station_and_keep_newest_name() {
        let rows = [
            row("a", Some("Alt"), 100, 1),
            row("b", Some("Beta"), 500, 2),
            row("a", Some("Neu"), 50, 3),
            row("a", None, 10, 4),
        ];
        let t = totals_by_station(&rows);
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].station_id.as_str(), t[0].secs), ("b", 500));
        assert_eq!((t[1].name.as_str(), t[1].secs), ("Neu", 160));
        assert!(totals_by_station(&[]).is_empty());
    }

    #[test]
    fn listen_time_format() {
        assert_eq!(format_listen_time(0), "0 min");
        assert_eq!(format_listen_time(59), "< 1 min");
        assert_eq!(format_listen_time(60), "1 min");
        assert_eq!(format_listen_time(3_599), "59 min");
        assert_eq!(format_listen_time(3_600), "1 h 0 min");
        assert_eq!(format_listen_time(7_500), "2 h 5 min");
    }
}
