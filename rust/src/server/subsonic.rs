//! Adapter für die Subsonic-API (Navidrome, Gonic, Airsonic, Ampache, …).
//!
//! Doku: <http://www.subsonic.org/pages/api.jsp> und <https://opensubsonic.netlify.app/>
//!
//! # Anmeldung
//! Subsonic nutzt "Token-Auth": `t = md5(passwort + salt)`, `s = salt`.
//! Das Passwort selbst geht nie über das Netz. Wir speichern auch nur Token
//! und Salt, nicht das Passwort.
//! Achtung: Das Token ist trotzdem passwortgleich (wer es hat, kommt rein).
//! TODO: später im Android-Keystore verschlüsseln.
//!
//! Nextcloud Music und Ampache brauchen stattdessen "Legacy-Auth" mit einem
//! API-Key. Das kommt als eigene Option im Login dazu.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use md5::{Digest, Md5};
use rand::distributions::{Alphanumeric, DistString};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::api::models::{
    Album, AlbumDetail, Artist, ArtistDetail, LyricLine, Lyrics, Playlist, PlaylistDetail,
    RadioSeedKind, ReplayGainInfo, SearchResult, ServerInfo, ServerKind, StarKind, Starred, Station,
    Track,
};
use crate::api::settings::{AudioFormat, StreamQuality};
use crate::core::playlist_edit::PlaylistEntry;
use crate::server::RemotePlayQueue;

/// Höchste API-Version, die wir sprechen. Navidrome versteht 1.16.1.
const API_VERSION: &str = "1.16.1";
/// Name, unter dem die App beim Server auftaucht (z. B. in Navidromes "Player"-Liste).
const CLIENT_NAME: &str = "Nocturne";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubsonicCredentials {
    /// Basis-URL ohne `/rest`, z. B. `https://music.example.org`
    pub base_url: String,
    pub username: String,
    pub token: String,
    pub salt: String,
}

impl SubsonicCredentials {
    /// Erzeugt Token + Salt aus dem Passwort. Das Passwort wird danach verworfen.
    pub fn from_password(base_url: &str, username: &str, password: &str) -> Self {
        // Neues zufälliges Salt bei jeder Anmeldung, so wie es die API empfiehlt.
        let salt = Alphanumeric.sample_string(&mut rand::thread_rng(), 12);
        Self {
            base_url: normalize_base_url(base_url),
            username: username.to_owned(),
            token: make_token(password, &salt),
            salt,
        }
    }
}

/// Wandelt einen Zeitstempel wie "2024-01-01T12:00:00Z" in Unix-Sekunden um.
///
/// Bewusst von Hand statt mit einem Datums-Crate: Wir brauchen nur dieses
/// eine feste Format und nur tagesgenaue Vergleiche ("vor 30 Tagen
/// hinzugefügt"). Zeitzonen-Angaben am Ende werden deshalb ignoriert.
pub(crate) fn parse_iso_utc(s: &str) -> Option<i64> {
    let num = |from: usize, to: usize| s.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, min, sec) = (num(11, 13).unwrap_or(0), num(14, 16).unwrap_or(0), num(17, 19).unwrap_or(0));
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Tage seit 1970-01-01 (Standard-Formel "days from civil").
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + sec)
}

fn make_token(password: &str, salt: &str) -> String {
    let mut h = Md5::new();
    h.update(password.as_bytes());
    h.update(salt.as_bytes());
    hex::encode(h.finalize())
}

/// Nutzer tippen URLs sehr unterschiedlich ein. Wir machen daraus immer
/// `https://host[:port][/pfad]` ohne abschließenden Schrägstrich.
fn normalize_base_url(input: &str) -> String {
    let mut s = input.trim().trim_end_matches('/').to_owned();
    if !s.starts_with("http://") && !s.starts_with("https://") {
        // HTTPS als Standard: Bei HTTP gehen Token und Musik im Klartext übers Netz.
        s = format!("https://{s}");
    }
    if let Some(stripped) = s.strip_suffix("/rest") {
        s = stripped.to_owned();
    }
    s
}

pub struct SubsonicClient {
    creds: SubsonicCredentials,
    http: reqwest::Client,
}

impl SubsonicClient {
    pub fn new(creds: SubsonicCredentials) -> Result<Self> {
        let http = reqwest::Client::builder()
            // Lieber früh einen klaren Fehler anzeigen, als ewig zu hängen,
            // wenn der Server zu Hause nicht erreichbar ist.
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            // gzip wird nicht aktiviert, die JSON-Antworten sind klein; das
            // spart ein weiteres Crate in der APK.
            .build()?;
        Ok(Self { creds, http })
    }

    pub fn credentials(&self) -> &SubsonicCredentials {
        &self.creds
    }

    /// Baut eine vollständige URL inkl. Anmeldedaten.
    ///
    /// Subsonic erwartet die Anmeldung als Query-Parameter in JEDER Anfrage.
    /// Das gilt auch für Stream- und Cover-URLs, die ExoPlayer bzw. Flutter
    /// selbst laden. Deshalb bauen wir fertige URLs, statt Header zu setzen.
    fn url(&self, endpoint: &str, params: &[(&str, &str)]) -> String {
        let mut url = Url::parse(&format!("{}/rest/{endpoint}", self.creds.base_url))
            .unwrap_or_else(|_| Url::parse("https://invalid.invalid").unwrap());
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("u", &self.creds.username)
                .append_pair("t", &self.creds.token)
                .append_pair("s", &self.creds.salt)
                .append_pair("v", API_VERSION)
                .append_pair("c", CLIENT_NAME)
                .append_pair("f", "json");
            for (k, v) in params {
                q.append_pair(k, v);
            }
        }
        url.into()
    }

    /// Führt eine Anfrage aus und packt die `subsonic-response`-Hülle aus.
    async fn get<T: for<'de> Deserialize<'de>>(
        &self,
        endpoint: &str,
        params: &[(&str, &str)],
    ) -> Result<Envelope<T>> {
        let body = self
            .http
            .get(self.url(endpoint, params))
            .send()
            .await
            .with_context(|| format!("Server nicht erreichbar ({endpoint})"))?
            .error_for_status()?
            .bytes()
            .await?;
        parse_envelope(&body)
    }

    pub async fn ping(&self) -> Result<ServerInfo> {
        let r: Envelope<serde_json::Value> = self.get("ping", &[]).await?;
        Ok(ServerInfo {
            kind: ServerKind::Subsonic,
            server_type: r.server_type,
            server_version: r.server_version,
            api_version: r.version,
            open_subsonic: r.open_subsonic,
        })
    }

    /// Zuletzt hinzugefügte Alben.
    pub async fn newest_albums(&self, count: u32) -> Result<Vec<Album>> {
        self.album_list("newest", count).await
    }

    /// Zuletzt gehörte Alben.
    pub async fn recent_albums(&self, count: u32) -> Result<Vec<Album>> {
        self.album_list("recent", count).await
    }

    /// `type` z. B. "newest" (neu hinzugefügt) oder "recent" (zuletzt gehört).
    pub async fn album_list(&self, list_type: &str, count: u32) -> Result<Vec<Album>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "albumList2", default)]
            list: AlbumList,
        }
        #[derive(Deserialize, Default)]
        struct AlbumList {
            #[serde(default)]
            album: Vec<SAlbum>,
        }
        let count = count.to_string();
        let r: Envelope<R> =
            self.get("getAlbumList2", &[("type", list_type), ("size", &count)]).await?;
        Ok(r.body.list.album.into_iter().map(Into::into).collect())
    }

    pub async fn album(&self, id: &str) -> Result<AlbumDetail> {
        #[derive(Deserialize)]
        struct R {
            album: SAlbumWithSongs,
        }
        let r: Envelope<R> = self.get("getAlbum", &[("id", id)]).await?;
        let a = r.body.album;
        Ok(AlbumDetail {
            album: a.album.into(),
            tracks: a.song.into_iter().map(Into::into).collect(),
        })
    }

    pub async fn search(&self, query: &str) -> Result<SearchResult> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "searchResult3", default)]
            result: SSearch,
        }
        #[derive(Deserialize, Default)]
        struct SSearch {
            #[serde(default)]
            artist: Vec<SArtist>,
            #[serde(default)]
            album: Vec<SAlbum>,
            #[serde(default)]
            song: Vec<SSong>,
        }
        let r: Envelope<R> = self
            .get(
                "search3",
                &[("query", query), ("artistCount", "10"), ("albumCount", "20"), ("songCount", "50")],
            )
            .await?;
        Ok(SearchResult {
            artists: r.body.result.artist.into_iter().map(Into::into).collect(),
            albums: r.body.result.album.into_iter().map(Into::into).collect(),
            tracks: r.body.result.song.into_iter().map(Into::into).collect(),
        })
    }

    /// Alle Alben alphabetisch, seitenweise (für den Bibliothek-Tab).
    pub async fn albums_page(&self, offset: u32, size: u32) -> Result<Vec<Album>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "albumList2", default)]
            list: AlbumList,
        }
        #[derive(Deserialize, Default)]
        struct AlbumList {
            #[serde(default)]
            album: Vec<SAlbum>,
        }
        let (offset, size) = (offset.to_string(), size.to_string());
        let r: Envelope<R> = self
            .get(
                "getAlbumList2",
                &[("type", "alphabeticalByName"), ("size", &size), ("offset", &offset)],
            )
            .await?;
        Ok(r.body.list.album.into_iter().map(Into::into).collect())
    }

    /// Alle Künstler. Subsonic liefert sie nach Anfangsbuchstaben gruppiert;
    /// wir machen daraus eine flache, bereits sortierte Liste.
    pub async fn artists(&self) -> Result<Vec<Artist>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            artists: Indexes,
        }
        #[derive(Deserialize, Default)]
        struct Indexes {
            #[serde(default)]
            index: Vec<Index>,
        }
        #[derive(Deserialize)]
        struct Index {
            #[serde(default)]
            artist: Vec<SArtist>,
        }
        let r: Envelope<R> = self.get("getArtists", &[]).await?;
        Ok(r.body.artists.index.into_iter().flat_map(|i| i.artist).map(Into::into).collect())
    }

    pub async fn artist(&self, id: &str) -> Result<ArtistDetail> {
        #[derive(Deserialize)]
        struct R {
            artist: SArtistWithAlbums,
        }
        #[derive(Deserialize)]
        struct SArtistWithAlbums {
            #[serde(flatten)]
            artist: SArtist,
            #[serde(default)]
            album: Vec<SAlbum>,
        }
        let r: Envelope<R> = self.get("getArtist", &[("id", id)]).await?;
        let a = r.body.artist;
        Ok(ArtistDetail {
            artist: a.artist.into(),
            albums: a.album.into_iter().map(Into::into).collect(),
        })
    }

    pub async fn playlists(&self) -> Result<Vec<Playlist>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            playlists: Wrapper,
        }
        #[derive(Deserialize, Default)]
        struct Wrapper {
            #[serde(default)]
            playlist: Vec<SPlaylist>,
        }
        let r: Envelope<R> = self.get("getPlaylists", &[]).await?;
        Ok(r.body.playlists.playlist.into_iter().map(|p| self.to_playlist(p)).collect())
    }

    pub async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        #[derive(Deserialize)]
        struct R {
            playlist: SPlaylistWithSongs,
        }
        let r: Envelope<R> = self.get("getPlaylist", &[("id", id)]).await?;
        let p = r.body.playlist;
        Ok(PlaylistDetail {
            playlist: self.to_playlist(p.playlist),
            tracks: p.entry.into_iter().map(Into::into).collect(),
        })
    }

    /// Wandelt eine Playlist um und bestimmt dabei, ob sie schreibgeschützt ist.
    fn to_playlist(&self, p: SPlaylist) -> Playlist {
        let read_only = playlist_read_only(&p, &self.creds.username);
        Playlist { read_only, ..p.into() }
    }

    // -----------------------------------------------------------------------
    // Playlists bearbeiten
    // -----------------------------------------------------------------------

    /// Einträge der Playlist. Subsonic hat keine Eintrags-IDs; als Ersatz
    /// steht die Position darin (siehe `core::playlist_edit`).
    pub async fn playlist_entries(&self, id: &str) -> Result<Vec<PlaylistEntry>> {
        let detail = self.playlist(id).await?;
        Ok(detail
            .tracks
            .into_iter()
            .enumerate()
            .map(|(i, t)| PlaylistEntry { track_id: t.id, entry_id: i.to_string() })
            .collect())
    }

    /// Entfernt Titel an den angegebenen Positionen (`updatePlaylist` mit
    /// `songIndexToRemove`). Die Positionen beziehen sich alle auf die Liste
    /// VOR dem Entfernen; der Server rechnet das selbst richtig um.
    pub async fn remove_playlist_indices(&self, playlist_id: &str, indices: &[u32]) -> Result<()> {
        let texts: Vec<String> = indices.iter().map(u32::to_string).collect();
        let params = remove_params(playlist_id, &texts);
        let _: Envelope<serde_json::Value> = self.get("updatePlaylist", &params).await?;
        Ok(())
    }

    /// Ersetzt den Inhalt einer bestehenden Playlist komplett (für das
    /// Umsortieren: Subsonic kennt kein "Verschieben").
    ///
    /// Anders als `write_playlist` legt das hier NIE eine neue Playlist an:
    /// Fehlt die Playlist am Server, soll der Nutzer das sehen, statt
    /// plötzlich eine Kopie zu haben.
    pub async fn replace_playlist_tracks(&self, playlist_id: &str, song_ids: &[String]) -> Result<()> {
        self.post_create_playlist(Some(playlist_id), "", song_ids).await.map(|_| ())
    }

    pub async fn rename_playlist(&self, playlist_id: &str, name: &str) -> Result<()> {
        let _: Envelope<serde_json::Value> =
            self.get("updatePlaylist", &[("playlistId", playlist_id), ("name", name)]).await?;
        Ok(())
    }

    pub async fn delete_playlist(&self, playlist_id: &str) -> Result<()> {
        let _: Envelope<serde_json::Value> = self.get("deletePlaylist", &[("id", playlist_id)]).await?;
        Ok(())
    }

    /// Bewertung 1–5 setzen, 0 entfernt sie (`setRating`). Gilt laut API für
    /// Titel und "Ordner"; Navidrome nimmt auch Album- und Künstler-IDs an.
    pub async fn set_rating(&self, _kind: StarKind, id: &str, rating: u32) -> Result<()> {
        let rating = rating.min(5).to_string();
        let _: Envelope<serde_json::Value> = self.get("setRating", &[("id", id), ("rating", &rating)]).await?;
        Ok(())
    }

    /// Legt eine neue Playlist mit den angegebenen Titeln an.
    pub async fn create_playlist(&self, name: &str, song_ids: &[String]) -> Result<()> {
        let mut params: Vec<(&str, &str)> = vec![("name", name)];
        // Subsonic erwartet denselben Parameter mehrfach: songId=1&songId=2 …
        params.extend(song_ids.iter().map(|id| ("songId", id.as_str())));
        let _: Envelope<serde_json::Value> = self.get("createPlaylist", &params).await?;
        Ok(())
    }

    pub async fn add_to_playlist(&self, playlist_id: &str, song_ids: &[String]) -> Result<()> {
        let mut params: Vec<(&str, &str)> = vec![("playlistId", playlist_id)];
        params.extend(song_ids.iter().map(|id| ("songIdToAdd", id.as_str())));
        let _: Envelope<serde_json::Value> = self.get("updatePlaylist", &params).await?;
        Ok(())
    }

    pub async fn starred(&self) -> Result<Starred> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "starred2", default)]
            starred: S,
        }
        #[derive(Deserialize, Default)]
        struct S {
            #[serde(default)]
            artist: Vec<SArtist>,
            #[serde(default)]
            album: Vec<SAlbum>,
            #[serde(default)]
            song: Vec<SSong>,
        }
        let r: Envelope<R> = self.get("getStarred2", &[]).await?;
        Ok(Starred {
            artists: r.body.starred.artist.into_iter().map(Into::into).collect(),
            albums: r.body.starred.album.into_iter().map(Into::into).collect(),
            tracks: r.body.starred.song.into_iter().map(Into::into).collect(),
        })
    }

    /// Favorit setzen oder entfernen.
    pub async fn set_starred(&self, kind: StarKind, id: &str, starred: bool) -> Result<()> {
        let param = match kind {
            StarKind::Track => "id",
            StarKind::Album => "albumId",
            StarKind::Artist => "artistId",
        };
        let endpoint = if starred { "star" } else { "unstar" };
        let _: Envelope<serde_json::Value> = self.get(endpoint, &[(param, id)]).await?;
        Ok(())
    }

    /// Meldet dem Server eine Wiedergabe.
    ///
    /// `submission = false` heißt "läuft gerade" (für die Anzeige am Server),
    /// `true` heißt "wurde gehört" (zählt als Wiedergabe). `time_ms` ist der
    /// Zeitpunkt des Hörens, damit offline Gehörtes später mit dem richtigen
    /// Datum nachgereicht werden kann.
    pub async fn scrobble(&self, song_id: &str, time_ms: Option<i64>, submission: bool) -> Result<()> {
        let time = time_ms.map(|t| t.to_string());
        let mut params: Vec<(&str, &str)> =
            vec![("id", song_id), ("submission", if submission { "true" } else { "false" })];
        if let Some(t) = &time {
            params.push(("time", t));
        }
        let _: Envelope<serde_json::Value> = self.get("scrobble", &params).await?;
        Ok(())
    }

    /// Songtexte über die OpenSubsonic-Erweiterung `getLyricsBySongId`.
    /// Server ohne diese Erweiterung liefern einen Fehler; den behandeln wir
    /// als "kein Text vorhanden", weil das für den Nutzer dasselbe ist.
    pub async fn lyrics(&self, song_id: &str) -> Result<Option<Lyrics>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "lyricsList", default)]
            list: List,
        }
        #[derive(Deserialize, Default)]
        struct List {
            #[serde(rename = "structuredLyrics", default)]
            structured: Vec<Structured>,
        }
        #[derive(Deserialize)]
        struct Structured {
            #[serde(default)]
            synced: bool,
            #[serde(default)]
            line: Vec<Line>,
        }
        #[derive(Deserialize)]
        struct Line {
            start: Option<u32>,
            #[serde(default)]
            value: String,
        }
        let Ok(r) = self.get::<R>("getLyricsBySongId", &[("id", song_id)]).await else {
            return Ok(None);
        };
        let mut all = r.body.list.structured;
        // Synchronisierte Fassung bevorzugen, falls es mehrere gibt.
        all.sort_by_key(|s| !s.synced);
        Ok(all.into_iter().next().filter(|s| !s.line.is_empty()).map(|s| Lyrics {
            synced: s.synced,
            lines: s
                .line
                .into_iter()
                .map(|l| LyricLine { start_ms: l.start, text: l.value })
                .collect(),
        }))
    }

    /// Alle Titel der Bibliothek, seitenweise (für die lokale Kopie, auf
    /// der die Smart-Playlists rechnen).
    ///
    /// Subsonic hat dafür keinen eigenen Endpunkt. Üblich ist `search3` mit
    /// leerer Suche: Navidrome und andere OpenSubsonic-Server liefern dann
    /// alle Titel.
    pub async fn songs_page(&self, offset: u32, size: u32) -> Result<Vec<Track>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "searchResult3", default)]
            result: S,
        }
        #[derive(Deserialize, Default)]
        struct S {
            #[serde(default)]
            song: Vec<SSong>,
        }
        let (offset, size) = (offset.to_string(), size.to_string());
        let r: Envelope<R> = self
            .get(
                "search3",
                &[
                    ("query", ""),
                    ("artistCount", "0"),
                    ("albumCount", "0"),
                    ("songCount", &size),
                    ("songOffset", &offset),
                ],
            )
            .await?;
        Ok(r.body.result.song.into_iter().map(Into::into).collect())
    }

    /// Schreibt eine Playlist komplett neu (für gespiegelte Smart-Playlists).
    ///
    /// Mit `existing_id` wird der Inhalt dieser Playlist ersetzt, sonst eine
    /// neue angelegt. Gibt die ID der Playlist zurück, falls der Server sie
    /// meldet.
    ///
    /// POST statt GET: Bei hunderten Titeln wäre die Adresse mit allen IDs
    /// länger, als viele Server und Proxys erlauben.
    pub async fn write_playlist(
        &self,
        existing_id: Option<&str>,
        name: &str,
        song_ids: &[String],
    ) -> Result<Option<String>> {
        match existing_id {
            // Wurde die Playlist am Server gelöscht, schlägt das Ersetzen
            // fehl. Dann legen wir sie einfach neu an.
            Some(id) => match self.post_create_playlist(Some(id), name, song_ids).await {
                Ok(new_id) => Ok(new_id.or_else(|| Some(id.to_owned()))),
                Err(_) => self.post_create_playlist(None, name, song_ids).await,
            },
            None => self.post_create_playlist(None, name, song_ids).await,
        }
    }

    /// `createPlaylist` per POST: mit `playlist_id` ersetzt es den Inhalt
    /// dieser Playlist, sonst legt es eine neue mit `name` an. Gibt die ID
    /// zurück, falls der Server sie meldet.
    ///
    /// POST statt GET: Bei hunderten Titeln wäre die Adresse mit allen IDs
    /// länger, als viele Server und Proxys erlauben.
    async fn post_create_playlist(
        &self,
        playlist_id: Option<&str>,
        name: &str,
        song_ids: &[String],
    ) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct R {
            playlist: Option<SPlaylist>,
        }
        let mut form: Vec<(&str, &str)> = vec![
            ("u", &self.creds.username),
            ("t", &self.creds.token),
            ("s", &self.creds.salt),
            ("v", API_VERSION),
            ("c", CLIENT_NAME),
            ("f", "json"),
        ];
        match playlist_id {
            Some(id) => form.push(("playlistId", id)),
            None => form.push(("name", name)),
        }
        form.extend(song_ids.iter().map(|s| ("songId", s.as_str())));
        let body = self
            .http
            .post(format!("{}/rest/createPlaylist", self.creds.base_url))
            .form(&form)
            .send()
            .await
            .context("Server nicht erreichbar (createPlaylist)")?
            .error_for_status()?
            .bytes()
            .await?;
        let env: Envelope<R> = parse_envelope(&body)?;
        Ok(env.body.playlist.map(|p| p.id))
    }

    // -----------------------------------------------------------------------
    // Radio / Autoplay: ähnliche Titel
    // -----------------------------------------------------------------------

    /// Ähnliche Titel zu einem Titel, Album oder Künstler.
    ///
    /// * `getSimilarSongs` nimmt laut API eine Titel-, Album- oder
    ///   Künstler-ID (Ordner-Struktur, Navidrome akzeptiert auch ID3-IDs).
    /// * `getSimilarSongs2` nimmt eine Künstler-ID (ID3) und ist bei
    ///   Künstlern die genauere Wahl, deshalb dort zuerst.
    ///
    /// Leere Liste statt Fehler, wenn der Server nichts weiß oder den Aufruf
    /// nicht kennt: Navidrome braucht dafür einen externen Dienst (Last.fm-
    /// Schlüssel o. Ä.); ohne ihn liefert es keine oder eine leere Liste. Die
    /// Aufrufer weichen dann EHRLICH benannt auf Genre/Zufall aus. Netzfehler
    /// (Server nicht erreichbar) bleiben Fehler.
    pub async fn similar_tracks(&self, kind: RadioSeedKind, id: &str, count: u32) -> Result<Vec<Track>> {
        #[derive(Deserialize)]
        struct R1 {
            #[serde(rename = "similarSongs", default)]
            list: Songs,
        }
        #[derive(Deserialize)]
        struct R2 {
            #[serde(rename = "similarSongs2", default)]
            list: Songs,
        }
        #[derive(Deserialize, Default)]
        struct Songs {
            #[serde(default)]
            song: Vec<SSong>,
        }
        let count_s = count.to_string();
        let params = [("id", id), ("count", count_s.as_str())];
        if kind == RadioSeedKind::Artist {
            match self.get::<R2>("getSimilarSongs2", &params).await {
                Ok(r) if !r.body.list.song.is_empty() => {
                    return Ok(r.body.list.song.into_iter().map(Into::into).collect());
                }
                Ok(_) => {}
                Err(e) if is_server_answer(&e) => {}
                Err(e) => return Err(e),
            }
        }
        match self.get::<R1>("getSimilarSongs", &params).await {
            Ok(r) => Ok(r.body.list.song.into_iter().map(Into::into).collect()),
            Err(e) if is_server_answer(&e) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    // -----------------------------------------------------------------------
    // Radiosender (Internet-Radio, Roadmap Punkt 2b)
    // -----------------------------------------------------------------------

    /// Die am Server eingetragenen Sender. `None` = der Server kennt die
    /// Funktion nicht (dann blendet die App den Bereich aus). Netz- und
    /// Anmeldefehler bleiben Fehler.
    pub async fn radio_stations(&self) -> Result<Option<Vec<Station>>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "internetRadioStations", default)]
            list: SStations,
        }
        match self.get::<R>("getInternetRadioStations", &[]).await {
            Ok(r) => Ok(Some(r.body.list.into_stations())),
            Err(e) if is_server_answer(&e) || is_missing_endpoint(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Hat das angemeldete Konto Admin-Rechte (`getUser`, `adminRole`)?
    /// Navidrome lässt nur Admins Sender anlegen, ändern und löschen. Im
    /// Zweifel `false`: lieber Knöpfe ausblenden als solche zeigen, die immer
    /// scheitern.
    pub async fn is_admin(&self) -> bool {
        #[derive(Deserialize)]
        struct R {
            user: SUser,
        }
        self.get::<R>("getUser", &[("username", &self.creds.username)])
            .await
            .map(|r| r.body.user.admin_role)
            .unwrap_or(false)
    }

    /// Legt einen Sender an (`id` = `None`) oder ändert ihn.
    pub async fn save_radio_station(
        &self,
        id: Option<&str>,
        name: &str,
        stream_url: &str,
        home_page_url: &str,
    ) -> Result<()> {
        let (endpoint, params) = station_params(id, name, stream_url, home_page_url);
        let _: Envelope<serde_json::Value> = self.get(endpoint, &params).await?;
        Ok(())
    }

    pub async fn delete_radio_station(&self, id: &str) -> Result<()> {
        let _: Envelope<serde_json::Value> = self.get("deleteInternetRadioStation", &[("id", id)]).await?;
        Ok(())
    }

    /// Kennzeichnet Server und Konto (für den lokalen Sender-Zwischenspeicher).
    pub fn account_key(&self) -> String {
        format!("{}|{}", self.creds.base_url, self.creds.username)
    }

    // -----------------------------------------------------------------------
    // Geräteübergreifend weitermachen: savePlayQueue / getPlayQueue
    // -----------------------------------------------------------------------

    /// Speichert die Warteschlange am Server (ersetzt den vorigen Stand).
    ///
    /// `client` steht als `c` in der Anfrage; Navidrome merkt sich ihn als
    /// `changedBy`. Daran erkennt ein anderes Gerät, dass der Stand NICHT von
    /// ihm selbst stammt. POST statt GET: Hunderte Titel-IDs würden die
    /// Adresse zu lang machen (siehe `post_create_playlist`).
    pub async fn save_play_queue(
        &self,
        song_ids: &[String],
        current: Option<&str>,
        position_ms: i64,
        client: &str,
    ) -> Result<()> {
        let position = position_ms.max(0).to_string();
        let mut form: Vec<(&str, &str)> = song_ids.iter().map(|s| ("id", s.as_str())).collect();
        if let Some(c) = current {
            form.push(("current", c));
        }
        form.push(("position", &position));
        let _: Envelope<serde_json::Value> = self.post("savePlayQueue", &form, client).await?;
        Ok(())
    }

    /// Liest die am Server gespeicherte Warteschlange. `None`, wenn es keine
    /// gibt (leere Antwort oder Fehler 70 „nicht gefunden“).
    pub async fn get_play_queue(&self) -> Result<Option<RemotePlayQueue>> {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "playQueue")]
            queue: Option<SPlayQueue>,
        }
        let r = match self.get::<R>("getPlayQueue", &[]).await {
            Ok(r) => r,
            Err(e) if is_server_answer(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(r.body.queue.and_then(SPlayQueue::into_remote))
    }

    /// POST mit Anmeldung im Formular und eigenem Client-Namen `c`.
    async fn post<T: for<'de> Deserialize<'de>>(
        &self,
        endpoint: &str,
        params: &[(&str, &str)],
        client: &str,
    ) -> Result<Envelope<T>> {
        let mut form: Vec<(&str, &str)> = vec![
            ("u", &self.creds.username),
            ("t", &self.creds.token),
            ("s", &self.creds.salt),
            ("v", API_VERSION),
            ("c", client),
            ("f", "json"),
        ];
        form.extend_from_slice(params);
        let body = self
            .http
            .post(format!("{}/rest/{endpoint}", self.creds.base_url))
            .form(&form)
            .send()
            .await
            .with_context(|| format!("Server nicht erreichbar ({endpoint})"))?
            .error_for_status()?
            .bytes()
            .await?;
        parse_envelope(&body)
    }

    /// Cover-URL in passender Größe.
    ///
    /// AKKU/DATEN: Immer die tatsächlich angezeigte Größe anfordern. Ein
    /// 3000x3000-Cover für ein 56-px-Listenbild kostet Datenvolumen, RAM und
    /// Rechenzeit fürs Verkleinern auf dem Handy.
    pub fn cover_url(&self, cover_id: &str, size: u32) -> String {
        let size = size.to_string();
        self.url("getCoverArt", &[("id", cover_id), ("size", &size)])
    }

    /// Stream-URL in gewünschter Qualität. Der Server wandelt um.
    pub fn stream_url(&self, song_id: &str, q: StreamQuality) -> String {
        let bitrate = q.bitrate_kbps.to_string();
        match q.format {
            // "raw" = Datei unverändert, ohne Umwandlung.
            AudioFormat::Original => self.url("stream", &[("id", song_id), ("format", "raw")]),
            other => {
                let fmt = match other {
                    AudioFormat::Opus => "opus",
                    AudioFormat::Aac => "aac",
                    AudioFormat::Mp3 => "mp3",
                    AudioFormat::Original => unreachable!(),
                };
                self.url(
                    "stream",
                    &[("id", song_id), ("format", fmt), ("maxBitRate", &bitrate)],
                )
            }
        }
    }
}

// ---------------------------------------------------------------------------
// JSON-Strukturen der Subsonic-API (nur intern; nach außen gehen api::models)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Outer<T> {
    #[serde(rename = "subsonic-response")]
    inner: Envelope<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope<T> {
    status: String,
    version: String,
    #[serde(rename = "type")]
    server_type: Option<String>,
    server_version: Option<String>,
    #[serde(default)]
    open_subsonic: bool,
    error: Option<SError>,
    /// Alle übrigen Felder (z. B. `albumList2`) landen im eigentlichen Inhalt.
    #[serde(flatten)]
    body: T,
}

#[derive(Deserialize)]
struct SError {
    code: i32,
    message: Option<String>,
}

/// Hat der Server geantwortet, nur eben mit einer Subsonic-Fehlermeldung
/// („nicht gefunden“, „nicht unterstützt“)? Dann ist das für Radio und
/// Warteschlange kein Fehler, sondern „hat nichts“. Netz- und
/// Anmeldefehler gehören NICHT dazu – die soll der Nutzer sehen.
fn is_server_answer(e: &anyhow::Error) -> bool {
    let msg = e.to_string();
    msg.starts_with("Serverfehler") && !msg.starts_with("Serverfehler 40") && !msg.starts_with("Serverfehler 41")
}

/// Antwortet der Server auf einen Endpunkt gar nicht als Subsonic-Server
/// (HTTP „gibt es nicht“)? Manche Server setzen so um, was ihnen fehlt.
fn is_missing_endpoint(e: &anyhow::Error) -> bool {
    e.downcast_ref::<reqwest::Error>()
        .and_then(|e| e.status())
        .is_some_and(|s| matches!(s.as_u16(), 404 | 410 | 501))
}

/// Endpunkt und Parameter zum Anlegen/Ändern eines Senders.
///
/// ACHTUNG: Im Antwort-Feld heißt es `homePageUrl`, im Anfrage-Parameter
/// `homepageUrl` (kleines p) – so steht es in der Subsonic-API. Beim Ändern
/// wird er immer mitgeschickt, damit man eine Webseite auch entfernen kann.
fn station_params<'a>(
    id: Option<&'a str>,
    name: &'a str,
    stream_url: &'a str,
    home_page_url: &'a str,
) -> (&'static str, Vec<(&'static str, &'a str)>) {
    let mut params = vec![("streamUrl", stream_url), ("name", name)];
    match id {
        Some(id) => {
            params.push(("id", id));
            params.push(("homepageUrl", home_page_url));
            ("updateInternetRadioStation", params)
        }
        None => {
            if !home_page_url.is_empty() {
                params.push(("homepageUrl", home_page_url));
            }
            ("createInternetRadioStation", params)
        }
    }
}

#[derive(Deserialize, Default)]
struct SStations {
    #[serde(rename = "internetRadioStation", default)]
    station: Vec<SStation>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SStation {
    id: serde_json::Value,
    name: Option<String>,
    stream_url: Option<String>,
    #[serde(alias = "homepageUrl")]
    home_page_url: Option<String>,
}

impl SStations {
    /// Einträge ohne ID oder Stream-Adresse sind nicht abspielbar und fallen
    /// weg. Sortiert nach Name, damit die Liste überall gleich aussieht.
    fn into_stations(self) -> Vec<Station> {
        let mut out: Vec<Station> = self
            .station
            .into_iter()
            .filter_map(|s| {
                // Manche Server schicken IDs als Zahl.
                let id = match s.id {
                    serde_json::Value::String(t) => t,
                    serde_json::Value::Number(n) => n.to_string(),
                    _ => return None,
                };
                let stream_url = s.stream_url.filter(|u| !u.trim().is_empty())?;
                (!id.is_empty()).then(|| Station {
                    name: s.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| stream_url.clone()),
                    id,
                    stream_url,
                    home_page_url: s.home_page_url.filter(|u| !u.trim().is_empty()),
                })
            })
            .collect();
        out.sort_by_key(|s| s.name.to_lowercase());
        out
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SUser {
    #[serde(default)]
    admin_role: bool,
}

/// `playQueue` aus `getPlayQueue`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SPlayQueue {
    current: Option<serde_json::Value>,
    position: Option<i64>,
    changed: Option<String>,
    changed_by: Option<String>,
    #[serde(default)]
    entry: Vec<SSong>,
}

impl SPlayQueue {
    fn into_remote(self) -> Option<RemotePlayQueue> {
        if self.entry.is_empty() {
            return None;
        }
        // `current` ist laut API eine ID; manche Server schicken sie als Zahl.
        let current = self.current.and_then(|v| match v {
            serde_json::Value::String(s) => Some(s),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
        Some(RemotePlayQueue {
            tracks: self.entry.into_iter().map(Into::into).collect(),
            current_id: current,
            position_ms: self.position.unwrap_or(0).max(0),
            changed_ms: self.changed.as_deref().and_then(parse_iso_utc).map(|s| s * 1000),
            changed_by: self.changed_by.filter(|c| !c.trim().is_empty()),
        })
    }
}

fn parse_envelope<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<Envelope<T>> {
    // Erst nur Status/Fehler prüfen: Bei einem Fehler fehlt der Inhalt, und
    // ein direktes Parsen von `T` würde eine unverständliche Meldung liefern.
    let status: Outer<serde_json::Value> =
        serde_json::from_slice(body).context("Antwort ist keine Subsonic-Antwort")?;
    if status.inner.status != "ok" {
        let (code, msg) = status
            .inner
            .error
            .map(|e| (e.code, e.message.unwrap_or_default()))
            .unwrap_or((0, String::new()));
        // Code 40 = falscher Benutzer/Passwort, 41 = Token-Auth nicht unterstützt.
        match code {
            40 => bail!("Benutzername oder Passwort falsch"),
            41 => bail!("Server unterstützt keine Token-Anmeldung (Legacy-Modus nötig)"),
            _ => bail!("Serverfehler {code}: {msg}"),
        }
    }
    let outer: Outer<T> = serde_json::from_slice(body)?;
    Ok(outer.inner)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SAlbum {
    id: String,
    #[serde(alias = "title")]
    name: String,
    artist: Option<String>,
    artist_id: Option<String>,
    cover_art: Option<String>,
    year: Option<u32>,
    song_count: Option<u32>,
    duration: Option<u32>,
    starred: Option<String>,
    /// OpenSubsonic: eigene Bewertung des Albums (Navidrome liefert sie).
    user_rating: Option<u32>,
}

impl From<SAlbum> for Album {
    fn from(a: SAlbum) -> Self {
        Album {
            id: a.id,
            name: a.name,
            artist: a.artist,
            artist_id: a.artist_id,
            cover_art_id: a.cover_art,
            year: a.year,
            song_count: a.song_count,
            duration_secs: a.duration,
            starred: a.starred.is_some(),
            user_rating: a.user_rating.filter(|r| *r > 0),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SPlaylist {
    id: String,
    name: String,
    song_count: Option<u32>,
    duration: Option<u32>,
    cover_art: Option<String>,
    owner: Option<String>,
    /// OpenSubsonic: "darf der angemeldete Nutzer sie ändern?" (Navidrome
    /// setzt das z. B. für Smart-Playlists aus `.nsp`-Dateien).
    #[serde(default)]
    readonly: bool,
}

impl From<SPlaylist> for Playlist {
    fn from(p: SPlaylist) -> Self {
        Playlist {
            id: p.id,
            name: p.name,
            song_count: p.song_count,
            duration_secs: p.duration,
            cover_art_id: p.cover_art,
            owner: p.owner,
            read_only: p.readonly,
        }
    }
}

#[derive(Deserialize)]
struct SPlaylistWithSongs {
    #[serde(flatten)]
    playlist: SPlaylist,
    #[serde(default)]
    entry: Vec<SSong>,
}

/// Schreibgeschützt, wenn der Server es sagt (OpenSubsonic `readonly`) ODER
/// die Playlist einem anderen Nutzer gehört. WARUM beides? Ältere Server
/// kennen `readonly` nicht, lassen aber trotzdem nur den Besitzer ändern
/// (öffentliche Playlists anderer sind sichtbar, aber nicht änderbar).
fn playlist_read_only(p: &SPlaylist, username: &str) -> bool {
    p.readonly || p.owner.as_deref().is_some_and(|o| !o.eq_ignore_ascii_case(username))
}

/// Parameter für `updatePlaylist` zum Entfernen mehrerer Positionen:
/// `songIndexToRemove` steht dafür mehrfach in der Adresse.
fn remove_params<'a>(playlist_id: &'a str, indices: &'a [String]) -> Vec<(&'a str, &'a str)> {
    let mut params = vec![("playlistId", playlist_id)];
    params.extend(indices.iter().map(|i| ("songIndexToRemove", i.as_str())));
    params
}

#[derive(Deserialize)]
struct SAlbumWithSongs {
    #[serde(flatten)]
    album: SAlbum,
    #[serde(default)]
    song: Vec<SSong>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SSong {
    id: String,
    title: String,
    artist: Option<String>,
    artist_id: Option<String>,
    album: Option<String>,
    album_id: Option<String>,
    cover_art: Option<String>,
    duration: Option<u32>,
    track: Option<u32>,
    disc_number: Option<u32>,
    year: Option<u32>,
    genre: Option<String>,
    /// Subsonic liefert hier das Datum des Favorisierens – vorhanden = Favorit.
    starred: Option<String>,
    /// OpenSubsonic-Erweiterung (Navidrome liefert das).
    replay_gain: Option<SReplayGain>,
    user_rating: Option<u32>,
    play_count: Option<u32>,
    /// Zeitpunkt des Hinzufügens, z. B. "2024-01-01T12:00:00Z".
    created: Option<String>,
    /// OpenSubsonic: Album-Künstler als Anzeigetext (Navidrome liefert ihn).
    display_album_artist: Option<String>,
    /// OpenSubsonic: Album-Künstler als Liste (Ersatz, falls der Text fehlt).
    #[serde(default)]
    album_artists: Vec<SNamed>,
}

/// `{ "id": …, "name": … }` – so stehen Künstler in OpenSubsonic-Listen.
#[derive(Deserialize)]
struct SNamed {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SReplayGain {
    track_gain: Option<f32>,
    album_gain: Option<f32>,
    track_peak: Option<f32>,
    album_peak: Option<f32>,
}

impl From<SSong> for Track {
    fn from(s: SSong) -> Self {
        Track {
            id: s.id,
            title: s.title,
            artist: s.artist,
            artist_id: s.artist_id,
            album: s.album,
            album_id: s.album_id,
            cover_art_id: s.cover_art,
            duration_secs: s.duration,
            track_number: s.track,
            disc_number: s.disc_number,
            year: s.year,
            genre: s.genre,
            starred: s.starred.is_some(),
            replay_gain: s.replay_gain.map(|r| ReplayGainInfo {
                track_gain_db: r.track_gain,
                album_gain_db: r.album_gain,
                track_peak: r.track_peak,
                album_peak: r.album_peak,
            }),
            user_rating: s.user_rating,
            play_count: s.play_count,
            added_at: s.created.as_deref().and_then(parse_iso_utc),
            album_artist: s
                .display_album_artist
                .filter(|a| !a.trim().is_empty())
                .or_else(|| s.album_artists.into_iter().map(|a| a.name).find(|n| !n.trim().is_empty())),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SArtist {
    id: String,
    name: String,
    cover_art: Option<String>,
    album_count: Option<u32>,
    starred: Option<String>,
    /// OpenSubsonic: eigene Bewertung des Künstlers.
    user_rating: Option<u32>,
}

impl From<SArtist> for Artist {
    fn from(a: SArtist) -> Self {
        Artist {
            id: a.id,
            name: a.name,
            cover_art_id: a.cover_art,
            album_count: a.album_count,
            starred: a.starred.is_some(),
            user_rating: a.user_rating.filter(|r| *r > 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Senderliste: Zahlen-ID, fehlende Felder, Sortierung nach Name.
    #[test]
    fn station_list_is_parsed() {
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "internetRadioStations", default)]
            list: SStations,
        }
        let body = br#"{"subsonic-response":{"status":"ok","version":"1.16.1","internetRadioStations":{
            "internetRadioStation":[
              {"id":"2","name":"Zeta","streamUrl":"http://z.example/s","homePageUrl":"http://z.example"},
              {"id":7,"name":"alpha","streamUrl":"http://a.example/list.pls","homePageUrl":""},
              {"id":"3","name":"Ohne Adresse"},
              {"id":"4","streamUrl":"http://n.example/s"}
            ]}}}"#;
        let env: Envelope<R> = parse_envelope(body).unwrap();
        let s = env.body.list.into_stations();
        assert_eq!(s.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["7", "4", "2"]);
        assert_eq!(s[0].name, "alpha");
        assert_eq!(s[0].home_page_url, None);
        assert_eq!(s[1].name, "http://n.example/s");
        assert_eq!(s[2].home_page_url.as_deref(), Some("http://z.example"));

        // Server ohne Sender lässt den Block leer oder ganz weg.
        let empty = br#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#;
        let env: Envelope<R> = parse_envelope(empty).unwrap();
        assert!(env.body.list.into_stations().is_empty());
    }

    #[test]
    fn station_write_parameters() {
        let (ep, p) = station_params(None, "N", "http://s", "");
        assert_eq!(ep, "createInternetRadioStation");
        assert!(!p.iter().any(|(k, _)| *k == "homepageUrl" || *k == "id"));
        let (ep, p) = station_params(Some("9"), "N", "http://s", "");
        assert_eq!(ep, "updateInternetRadioStation");
        assert!(p.contains(&("id", "9")) && p.contains(&("homepageUrl", "")));
    }

    /// Test gegen einen ECHTEN Server: den öffentlichen Navidrome-Demo-Server
    /// (Zugang "demo"/"demo", von Navidrome selbst veröffentlicht).
    ///
    /// Prüft, was die anderen Tests nicht können: ob unsere Strukturen zu den
    /// Antworten eines wirklichen Servers passen. Er braucht Internet und ist
    /// deshalb mit `#[ignore]` markiert; er läuft nur auf ausdrücklichen Wunsch:
    ///
    ///     cargo test live_demo_server -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_demo_server() {
        let client = SubsonicClient::new(SubsonicCredentials::from_password(
            "https://demo.navidrome.org",
            "demo",
            "demo",
        ))
        .unwrap();
        crate::core::runtime::block_on(async {
            let info = client.ping().await.expect("ping");
            println!("Server: {:?} {:?}, OpenSubsonic: {}", info.server_type, info.server_version, info.open_subsonic);

            let newest = client.album_list("newest", 5).await.expect("newest");
            assert!(!newest.is_empty(), "keine Alben");
            println!("Neu: {} Alben, erstes: {}", newest.len(), newest[0].name);

            let recent = client.album_list("recent", 5).await.expect("recent");
            println!("Zuletzt gehoert: {} Alben", recent.len());

            let album = client.album(&newest[0].id).await.expect("album");
            assert!(!album.tracks.is_empty(), "Album ohne Titel");
            let t = &album.tracks[0];
            println!("Titel: {} / {:?} / {:?} s / RG {:?}", t.title, t.artist, t.duration_secs, t.replay_gain);

            let page = client.albums_page(0, 3).await.expect("albums_page");
            assert_eq!(page.len(), 3);

            let artists = client.artists().await.expect("artists");
            assert!(!artists.is_empty());
            let artist = client.artist(&artists[0].id).await.expect("artist");
            println!("Kuenstler: {} ({} Alben)", artist.artist.name, artist.albums.len());

            let search = client.search("love").await.expect("search");
            println!("Suche 'love': {} Titel, {} Alben, {} Kuenstler", search.tracks.len(), search.albums.len(), search.artists.len());

            let songs = client.songs_page(0, 5).await.expect("songs_page");
            assert_eq!(songs.len(), 5, "leere Suche liefert nicht alle Titel");
            println!("Titel-Liste: added_at {:?}, play_count {:?}", songs[0].added_at, songs[0].play_count);

            let playlists = client.playlists().await.expect("playlists");
            println!("Playlists: {}", playlists.len());
            if let Some(p) = playlists.first() {
                let detail = client.playlist(&p.id).await.expect("playlist");
                println!("Playlist '{}': {} Titel", detail.playlist.name, detail.tracks.len());
            }

            let starred = client.starred().await.expect("starred");
            println!("Favoriten: {} Titel, {} Alben, {} Kuenstler", starred.tracks.len(), starred.albums.len(), starred.artists.len());

            let lyrics = client.lyrics(&t.id).await.expect("lyrics");
            println!("Songtext vorhanden: {}", lyrics.is_some());

            // Stream wirklich anfordern: Liefert der Server Audio in der
            // gewünschten Qualität? (Nur die ersten Bytes, kein ganzer Titel.)
            let url = client.stream_url(&t.id, StreamQuality { format: AudioFormat::Opus, bitrate_kbps: 96 });
            let resp = reqwest::Client::new().get(url).send().await.expect("stream");
            println!("Stream: HTTP {} / {:?}", resp.status(), resp.headers().get("content-type"));
            assert!(resp.status().is_success());

            let cover = client.cover_url(t.cover_art_id.as_deref().unwrap_or(""), 64);
            let resp = reqwest::Client::new().get(cover).send().await.expect("cover");
            println!("Cover: HTTP {} / {:?}", resp.status(), resp.headers().get("content-type"));
        });
    }

    /// Was der Demo-Server für Radio und „weiterhören“ liefert (nur lesen,
    /// nichts speichern – das Demo-Konto teilen sich viele):
    ///
    ///     cargo test live_demo_similar_and_play_queue -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_demo_similar_and_play_queue() {
        let client = SubsonicClient::new(SubsonicCredentials::from_password(
            "https://demo.navidrome.org",
            "demo",
            "demo",
        ))
        .unwrap();
        crate::core::runtime::block_on(async {
            let album = client.album_list("newest", 1).await.expect("newest");
            let detail = client.album(&album[0].id).await.expect("album");
            let t = &detail.tracks[0];
            let by_track = client.similar_tracks(RadioSeedKind::Track, &t.id, 20).await.expect("similar track");
            let by_album = client.similar_tracks(RadioSeedKind::Album, &album[0].id, 20).await.expect("similar album");
            let artist = t.artist_id.clone().unwrap_or_default();
            let by_artist = client.similar_tracks(RadioSeedKind::Artist, &artist, 20).await.expect("similar artist");
            println!(
                "Aehnlich: Titel {} / Album {} / Kuenstler {} (Album-Kuenstler {:?})",
                by_track.len(),
                by_album.len(),
                by_artist.len(),
                t.album_artist
            );
            let q = client.get_play_queue().await.expect("getPlayQueue");
            println!(
                "Gespeicherte Warteschlange: {:?}",
                q.map(|q| (q.tracks.len(), q.changed_by, q.changed_ms))
            );
        });
    }

    #[test]
    fn token_matches_subsonic_docs() {
        // Beispiel direkt aus der Subsonic-API-Doku.
        assert_eq!(make_token("sesame", "c19b2d"), "26719a1196d2a940705a59634eb18eab");
    }

    #[test]
    fn parses_iso_timestamps() {
        assert_eq!(parse_iso_utc("1970-01-01T00:00:00Z"), Some(0));
        // 2024-03-01 liegt nach einem Schalttag: prüft die Datumsformel.
        assert_eq!(parse_iso_utc("2024-03-01T12:00:00.123Z"), Some(1_709_294_400));
        assert_eq!(parse_iso_utc("kaputt"), None);
    }

    #[test]
    fn base_url_is_normalized() {
        assert_eq!(normalize_base_url("music.local:4533/"), "https://music.local:4533");
        assert_eq!(normalize_base_url("http://x/rest"), "http://x");
    }

    #[test]
    fn parses_album_with_songs() {
        let json = br#"{"subsonic-response":{"status":"ok","version":"1.16.1",
            "type":"navidrome","serverVersion":"0.58","openSubsonic":true,
            "album":{"id":"al1","name":"Album","artist":"K","coverArt":"al-1","songCount":1,
              "song":[{"id":"s1","title":"Lied","track":1,"duration":200,
                "starred":"2024-01-01T00:00:00Z","replayGain":{"trackGain":-6.5,"trackPeak":0.98}}]}}}"#;
        #[derive(Deserialize)]
        struct R {
            album: SAlbumWithSongs,
        }
        let env: Envelope<R> = parse_envelope(json).unwrap();
        assert!(env.open_subsonic);
        let t: Track = env.body.album.song.into_iter().next().unwrap().into();
        assert!(t.starred);
        assert_eq!(t.replay_gain.unwrap().track_gain_db, Some(-6.5));
    }

    #[test]
    fn wrong_password_gives_clear_error() {
        let json = br#"{"subsonic-response":{"status":"failed","version":"1.16.1",
            "error":{"code":40,"message":"Wrong username or password"}}}"#;
        let err = parse_envelope::<serde_json::Value>(json).err().unwrap();
        assert!(err.to_string().contains("Passwort falsch"));
    }

    fn test_client() -> SubsonicClient {
        SubsonicClient::new(SubsonicCredentials {
            base_url: "https://m.example".into(),
            username: "anna".into(),
            token: "t".into(),
            salt: "s".into(),
        })
        .unwrap()
    }

    /// Nachgebaute Antwort von Navidrome auf `getPlaylist`: eigene, fremde
    /// und Smart-Playlist (readonly) müssen richtig erkannt werden.
    #[test]
    fn playlist_read_only_from_owner_and_flag() {
        let json = br#"{"subsonic-response":{"status":"ok","version":"1.16.1","openSubsonic":true,
            "playlist":{"id":"p1","name":"Mix","owner":"Anna","songCount":2,"readonly":false,
              "entry":[{"id":"s1","title":"A"},{"id":"s1","title":"A"}]}}}"#;
        #[derive(Deserialize)]
        struct R {
            playlist: SPlaylistWithSongs,
        }
        let env: Envelope<R> = parse_envelope(json).unwrap();
        let c = test_client();
        let p = c.to_playlist(env.body.playlist.playlist);
        // Gleicher Nutzer (Groß-/Kleinschreibung egal) -> änderbar.
        assert!(!p.read_only);
        assert_eq!(env.body.playlist.entry.len(), 2);

        let foreign: SPlaylist = serde_json::from_str(r#"{"id":"p2","name":"X","owner":"bob"}"#).unwrap();
        assert!(c.to_playlist(foreign).read_only);
        let smart: SPlaylist =
            serde_json::from_str(r#"{"id":"p3","name":"S","owner":"anna","readonly":true}"#).unwrap();
        assert!(c.to_playlist(smart).read_only);
        // Ohne Besitzer-Angabe (manche Server) gilt sie als eigene.
        let plain: SPlaylist = serde_json::from_str(r#"{"id":"p4","name":"P"}"#).unwrap();
        assert!(!c.to_playlist(plain).read_only);
    }

    #[test]
    fn remove_and_rating_urls() {
        let c = test_client();
        let idx = vec!["1".to_owned(), "3".to_owned()];
        let url = c.url("updatePlaylist", &remove_params("p1", &idx));
        assert!(url.contains("playlistId=p1"));
        assert!(url.contains("songIndexToRemove=1&songIndexToRemove=3"));
        let url = c.url("setRating", &[("id", "s9"), ("rating", "0")]);
        assert!(url.contains("/rest/setRating?") && url.contains("rating=0"));
    }

    #[test]
    fn album_and_artist_ratings_are_read() {
        let a: SAlbum = serde_json::from_str(r#"{"id":"a","name":"A","userRating":4}"#).unwrap();
        assert_eq!(Album::from(a).user_rating, Some(4));
        // 0 heißt bei Subsonic "nicht bewertet".
        let a: SArtist = serde_json::from_str(r#"{"id":"r","name":"R","userRating":0}"#).unwrap();
        assert_eq!(Artist::from(a).user_rating, None);
    }

    /// Nachgebaute Navidrome-Antwort auf `getPlayQueue`.
    #[test]
    fn parses_play_queue() {
        let json = br#"{"subsonic-response":{"status":"ok","version":"1.16.1",
            "playQueue":{"current":"s2","position":61500,"username":"anna",
              "changed":"2026-12-06T20:15:00Z","changedBy":"Nocturne (Pixel 8 #ab12)",
              "entry":[{"id":"s1","title":"Eins","displayAlbumArtist":"Band"},
                       {"id":"s2","title":"Zwei","albumArtists":[{"id":"a","name":"Gruppe"}]}]}}}"#;
        #[derive(Deserialize)]
        struct R {
            #[serde(rename = "playQueue")]
            queue: Option<SPlayQueue>,
        }
        let env: Envelope<R> = parse_envelope(json).unwrap();
        let q = env.body.queue.unwrap().into_remote().unwrap();
        assert_eq!(q.tracks.len(), 2);
        assert_eq!(q.current_id.as_deref(), Some("s2"));
        assert_eq!(q.position_ms, 61_500);
        assert_eq!(q.changed_ms, Some(parse_iso_utc("2026-12-06T20:15:00Z").unwrap() * 1000));
        assert_eq!(q.changed_by.as_deref(), Some("Nocturne (Pixel 8 #ab12)"));
        // Album-Künstler aus beiden OpenSubsonic-Feldern.
        assert_eq!(q.tracks[0].album_artist.as_deref(), Some("Band"));
        assert_eq!(q.tracks[1].album_artist.as_deref(), Some("Gruppe"));

        // Leere Warteschlange = nichts gespeichert.
        let empty: SPlayQueue = serde_json::from_str(r#"{"current":null}"#).unwrap();
        assert!(empty.into_remote().is_none());
    }

    #[test]
    fn server_answers_are_not_network_errors() {
        assert!(is_server_answer(&anyhow::anyhow!("Serverfehler 70: not found")));
        assert!(is_server_answer(&anyhow::anyhow!("Serverfehler 0: nicht unterstützt")));
        // Anmeldefehler und Netzfehler sollen sichtbar bleiben.
        assert!(!is_server_answer(&anyhow::anyhow!("Serverfehler 40: falsch")));
        assert!(!is_server_answer(&anyhow::anyhow!("Server nicht erreichbar (getSimilarSongs)")));
    }

    #[test]
    fn similar_and_play_queue_urls() {
        let c = test_client();
        let url = c.url("getSimilarSongs2", &[("id", "ar1"), ("count", "20")]);
        assert!(url.contains("/rest/getSimilarSongs2?") && url.contains("id=ar1") && url.contains("count=20"));
    }

    #[test]
    fn stream_url_requests_transcoding() {
        let c = SubsonicClient::new(SubsonicCredentials {
            base_url: "https://m.example".into(),
            username: "u".into(),
            token: "t".into(),
            salt: "s".into(),
        })
        .unwrap();
        let u = c.stream_url("42", StreamQuality { format: AudioFormat::Opus, bitrate_kbps: 128 });
        assert!(u.starts_with("https://m.example/rest/stream?"));
        assert!(u.contains("format=opus") && u.contains("maxBitRate=128") && u.contains("id=42"));
    }
}
