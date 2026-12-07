//! Rechenkern des Jahresrückblicks „Dein Jahr in Klang“.
//!
//! Aufbau:
//!  - `Tz`, `period`        : Zeitraum und Ortszeit (ohne Zeitzonen-Bibliothek)
//!  - `compute`             : reine Rechnung aus Zeilen -> `YearInSound`
//!                            (keine Datenbank, dadurch einfach zu testen)
//!  - `year_in_sound`       : holt Zeilen aus der DB, rechnet, speichert
//!  - `available_years`     : welche Jahre sich auswählen lassen
//!  - `generate_test_listening` / `seed_test_data`: Testdaten fürs Debug-Werkzeug
//!
//! Alle Regeln (Schwellen, Gleichstände, Hörertyp) stehen als Konstanten und
//! Kommentare HIER, damit sie an einer Stelle nachlesbar und getestet sind.
//!
//! GLEICHSTÄNDE werden überall gleich und deterministisch aufgelöst:
//!  Bestenlisten: mehr Wiedergaben > mehr Hörzeit > Name (A–Z, ohne
//!  Groß/Klein) > interner Schlüssel. Tage/Monate/Serien: der FRÜHERE gewinnt.
//!  So zeigt derselbe Verlauf immer denselben Rückblick – wichtig, weil ein
//!  gespeicherter Rückblick sonst von einem neu gerechneten abwiche.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use crate::api::models::Track;
use crate::api::wrapped::{
    DayStat, ListenerKind, ListenerProfile, ListeningAge, MonthArtists, MonthStat, RadioSummary,
    Streak, TzOffset, WrappedEntry, WrappedTrack, YearInSound,
};
use crate::core::db::{self, RadioListenRow, WrappedPlayRow};

// ---------------------------------------------------------------------------
// Regeln
// ---------------------------------------------------------------------------

/// Ein Titel zählt ab mehr als 30 s (Festlegung des Nutzers).
///
/// Geprüft wird `>= 30` auf ganze Sekunden: Der Dienst meldet nur, was
/// MEHR als 30 000 ms lief, und die Brücke schneidet auf ganze Sekunden ab
/// (30 750 ms -> 30). Eine gespeicherte 30 heißt also „über 30 s“. Einzige
/// Unschärfe: Zeilen von vor v3 mit genau 30,0 s zählen mit (< 1 s Fehler).
pub const MIN_SECS: u32 = 30;

/// Mindestmenge für einen „echten“ Rückblick. Darunter wären Top-Listen und
/// Hörertyp Zufall; die Oberfläche sagt dann ehrlich, dass es noch zu wenig
/// ist, statt eine Nummer 1 aus zwei Titeln zu feiern.
pub const MIN_PLAYS: u32 = 25;
pub const MIN_DAYS: u32 = 3;

const TOP_TRACKS: usize = 100;
const TOP_LIST: usize = 10;
const MONTH_TOP: usize = 5;
const NEW_ARTISTS_SHOWN: usize = 5;

/// Hör-Alter: Alter, in dem Musik einen am meisten prägt (grobe Faustregel
/// aus der Musikpsychologie, „Reminiszenz-Hügel“ etwa 15–25 Jahre). Wer im
/// Mittel Musik aus 1995 hört, „klingt“ 2026 wie jemand mit 20 + 31 = 51.
const FORMATIVE_AGE: i32 = 20;
/// Mindestens so viele Wiedergaben mit bekanntem Jahr, sonst kein Hör-Alter.
const MIN_YEAR_PLAYS: u32 = 10;

/// Nachteule: Wiedergaben von 22:00 bis 4:59 Uhr Ortszeit.
const NIGHT_START_HOUR: u32 = 22;
const NIGHT_END_HOUR: u32 = 5;
/// Album-Sitzung: mindestens so viele Titel DESSELBEN Albums direkt
/// hintereinander (ohne anderen Titel dazwischen).
const ALBUM_RUN: usize = 4;

/// Hörertyp – jede Regel hat eine Schwelle; die Kennzahl geteilt durch die
/// Schwelle ergibt eine Punktzahl. Es gewinnt die höchste Punktzahl ab 1,0.
/// Bei exakt gleicher Punktzahl gilt die Reihenfolge Nachteule, Album-Hörer,
/// Entdecker, Wiederholer. Erreicht keine Regel 1,0: „Allrounder“.
///  - Nachteule:   ≥ 30 % der Wiedergaben zwischen 22 und 5 Uhr
///  - Album-Hörer: ≥ 50 % der Wiedergaben in Album-Sitzungen
///  - Entdecker:   ≥ 80 % verschiedene Titel (fast nichts doppelt)
///  - Wiederholer: ≥ 60 % Wiederholungen (≈ 2,5 Wiedergaben je Titel)
const NIGHT_OWL_SHARE: f64 = 0.30;
const ALBUM_LISTENER_SHARE: f64 = 0.50;
const EXPLORER_UNIQUE_SHARE: f64 = 0.80;
const REPEATER_REPEAT_SHARE: f64 = 0.60;

// ---------------------------------------------------------------------------
// Zeitzone und Kalender
// ---------------------------------------------------------------------------

/// Ortszeit als Folge von Versätzen (siehe `api::wrapped` zum WARUM).
#[derive(Debug, Clone)]
pub struct Tz {
    /// (ab UTC-Sekunde, Versatz in Sekunden), aufsteigend sortiert.
    changes: Vec<(i64, i64)>,
}

impl Tz {
    pub fn new(offsets: &[TzOffset]) -> Self {
        let mut changes: Vec<(i64, i64)> = offsets
            .iter()
            .map(|o| (o.from_utc, i64::from(o.offset_minutes) * 60))
            .collect();
        changes.sort_by_key(|c| c.0);
        Tz { changes }
    }

    /// Fester Versatz (Tests, oder wenn Dart nur einen Wert kennt).
    pub fn fixed(offset_minutes: i32) -> Self {
        Tz::new(&[TzOffset { from_utc: i64::MIN, offset_minutes }])
    }

    /// Versatz in Sekunden zum Zeitpunkt `utc`. Vor dem ersten Wechsel gilt
    /// der erste Versatz; ohne Angaben UTC.
    fn offset_at(&self, utc: i64) -> i64 {
        let i = self.changes.partition_point(|c| c.0 <= utc);
        match i {
            0 => self.changes.first().map(|c| c.1).unwrap_or(0),
            _ => self.changes[i - 1].1,
        }
    }

    /// UTC -> Ortszeit (Sekunden seit 1970 „auf der Wanduhr“).
    fn local(&self, utc: i64) -> i64 {
        utc + self.offset_at(utc)
    }

    /// Ortszeit -> UTC. Zwei Schritte, weil der Versatz vom Ergebnis
    /// abhängt. In der Lücke/Doppelstunde einer Umstellung liefert das
    /// einen der beiden möglichen Zeitpunkte – Mitternacht ist davon in
    /// Mitteleuropa nie betroffen (umgestellt wird um 2/3 Uhr).
    fn utc_of_local(&self, local: i64) -> i64 {
        let guess = local - self.offset_at(local);
        local - self.offset_at(guess)
    }
}

/// Tage seit 1970-01-01 -> (Jahr, Monat 1..12, Tag 1..31).
/// Algorithmus von Howard Hinnant („civil_from_days“), gilt für alle Daten
/// des gregorianischen Kalenders – eine Datums-Bibliothek lohnt dafür nicht.
pub(crate) fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + i64::from(m <= 2)) as i32, m, d)
}

/// Umkehrung von [`civil_from_days`].
pub(crate) fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn day_string(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Ortszeit-Angaben einer Wiedergabe.
#[derive(Debug, Clone, Copy)]
struct LocalTime {
    /// Tage seit 1970-01-01 (Ortszeit)
    day: i64,
    /// 1..=12
    month: u32,
    /// 0..=23
    hour: u32,
}

fn local_time(tz: &Tz, utc: i64) -> LocalTime {
    let local = tz.local(utc);
    let day = local.div_euclid(86_400);
    let (_, month, _) = civil_from_days(day);
    LocalTime { day, month, hour: (local.rem_euclid(86_400) / 3_600) as u32 }
}

/// Jahr (Ortszeit) eines Zeitpunkts.
fn local_year(tz: &Tz, utc: i64) -> i32 {
    civil_from_days(tz.local(utc).div_euclid(86_400)).0
}

/// Zeitraum eines Rückblicks in UTC-Sekunden; `end` ist exklusiv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: i64,
    pub end: i64,
    /// Stichtag vorbei -> steht fest.
    pub is_final: bool,
}

/// 1. Januar 00:00:00 bis 15. Dezember 23:59:59 Ortszeit (einschließlich),
/// vor dem Stichtag bis `now` (einschließlich).
///
/// Das Ende ist der 16. Dezember 00:00:00 EXKLUSIV: `played_at` sind ganze
/// Sekunden, `< 16.12. 00:00:00` ist also genau `<= 15.12. 23:59:59`.
pub fn period(year: i32, now: i64, tz: &Tz) -> Period {
    let start = tz.utc_of_local(days_from_civil(year, 1, 1) * 86_400);
    let cutoff = tz.utc_of_local(days_from_civil(year, 12, 16) * 86_400);
    if now >= cutoff {
        Period { start, end: cutoff, is_final: true }
    } else {
        // `max`: Für ein Jahr in der Zukunft ist der Zeitraum leer.
        Period { start, end: (now + 1).max(start), is_final: false }
    }
}

// ---------------------------------------------------------------------------
// Bestenlisten
// ---------------------------------------------------------------------------

/// Gruppierschlüssel für Künstler und Genres: getrimmt und klein (Unicode).
/// „Daft Punk“ und „daft punk “ sind derselbe Künstler; die bisherige
/// Statistik gruppiert ebenfalls nach dem Namen, nicht nach der ID.
pub(crate) fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn non_empty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Zähler für einen Eintrag einer Bestenliste.
#[derive(Debug, Clone, Default)]
struct Acc {
    key: String,
    id: Option<String>,
    name: String,
    subtitle: Option<String>,
    cover: Option<String>,
    plays: u32,
    secs: u64,
}

/// Bestenliste im Aufbau. Behält die Reihenfolge des ersten Auftretens;
/// angezeigt wird der Name, unter dem der Eintrag ZUERST auftauchte.
#[derive(Debug, Default)]
struct Tally {
    index: HashMap<String, usize>,
    items: Vec<Acc>,
}

impl Tally {
    fn add(
        &mut self,
        key: String,
        secs: u32,
        make: impl FnOnce() -> Acc,
        fill: impl FnOnce(&mut Acc),
    ) {
        let i = *self.index.entry(key.clone()).or_insert_with(|| {
            self.items.push(Acc { key, ..make() });
            self.items.len() - 1
        });
        let acc = &mut self.items[i];
        acc.plays += 1;
        acc.secs += u64::from(secs);
        // Fehlende ID/Cover aus späteren Zeilen ergänzen (manche Server
        // liefern sie nicht immer mit).
        fill(acc);
    }

    /// Sortiert nach der festen Gleichstandsregel (siehe Kopf der Datei).
    fn ranked(&self) -> Vec<Acc> {
        let mut v = self.items.clone();
        v.sort_by(|a, b| {
            b.plays
                .cmp(&a.plays)
                .then(b.secs.cmp(&a.secs))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.key.cmp(&b.key))
        });
        v
    }

    fn len(&self) -> usize {
        self.items.len()
    }
}

fn entry(a: Acc) -> WrappedEntry {
    WrappedEntry {
        key: a.key,
        id: a.id,
        name: a.name,
        subtitle: a.subtitle,
        cover_art_id: a.cover,
        plays: a.plays,
        secs: a.secs,
    }
}

fn top_entries(t: &Tally, n: usize) -> Vec<WrappedEntry> {
    t.ranked().into_iter().take(n).map(entry).collect()
}

fn fill_missing(acc: &mut Acc, id: &Option<String>, cover: &Option<String>) {
    if acc.id.is_none() {
        acc.id = id.clone();
    }
    if acc.cover.is_none() {
        acc.cover = cover.clone();
    }
}

fn add_artist(t: &mut Tally, row: &WrappedPlayRow) {
    let Some(name) = non_empty(&row.artist) else { return };
    t.add(
        name_key(name),
        row.listened_secs,
        || Acc { name: name.to_owned(), ..Default::default() },
        |a| fill_missing(a, &row.artist_id, &row.cover_art_id),
    );
}

fn album_key(row: &WrappedPlayRow) -> Option<String> {
    if let Some(id) = non_empty(&row.album_id) {
        return Some(format!("id:{id}"));
    }
    // Ohne ID: Name + Künstler, damit zwei Alben „Greatest Hits“
    // verschiedener Künstler nicht zusammenfallen.
    let name = non_empty(&row.album)?;
    Some(format!("n:{}\u{1f}{}", name_key(name), name_key(non_empty(&row.artist).unwrap_or(""))))
}

/// Titel aus der gespeicherten Zeile. Fällt das JSON aus (sehr alte oder
/// kaputte Zeile), reicht das Nötigste aus den Spalten zum Abspielen.
fn track_of(row: &WrappedPlayRow) -> Track {
    serde_json::from_str::<Track>(&row.track_json).unwrap_or_else(|_| Track {
        id: row.track_id.clone(),
        title: row.title.clone(),
        artist: row.artist.clone(),
        artist_id: row.artist_id.clone(),
        album: row.album.clone(),
        album_id: row.album_id.clone(),
        cover_art_id: row.cover_art_id.clone(),
        genre: row.genre.clone(),
        year: row.year.and_then(|y| u32::try_from(y).ok()),
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------
// Die Rechnung
// ---------------------------------------------------------------------------

/// Eingaben der Rechnung, die nicht aus den Zeilen des Zeitraums kommen.
pub struct Context<'a> {
    pub year: i32,
    pub period: Period,
    pub tz: &'a Tz,
    /// Künstler-Schlüssel (`name_key`), die VOR dem Zeitraum gehört wurden.
    pub known_artists: &'a HashSet<String>,
    /// Gibt es vor dem Zeitraum überhaupt Verlauf?
    pub history_before: bool,
    pub now: i64,
}

/// Reine Rechnung: Zeilen des Zeitraums -> Rückblick.
///
/// `rows` dürfen auch Zeilen außerhalb des Zeitraums oder unter 30 s
/// enthalten; beides wird hier verworfen (so sind Zählregel und Grenzen
/// direkt testbar). Erwartet `rows` nach (played_at, id) sortiert – so
/// liefert sie die Datenbank; für Album-Sitzungen zählt die Reihenfolge.
pub fn compute(ctx: &Context, rows: &[WrappedPlayRow], radio: &[RadioListenRow]) -> YearInSound {
    let p = ctx.period;
    let rows: Vec<&WrappedPlayRow> = rows
        .iter()
        .filter(|r| r.played_at >= p.start && r.played_at < p.end && r.listened_secs >= MIN_SECS)
        .collect();

    let mut total_secs = 0u64;
    let mut days: BTreeMap<i64, (u32, u64)> = BTreeMap::new();
    let mut months = [(0u32, 0u64); 12];
    let mut hours = vec![0u32; 24];
    let mut tracks = Tally::default();
    let mut last_row_of_track: HashMap<String, usize> = HashMap::new();
    let mut artists = Tally::default();
    let mut albums = Tally::default();
    let mut genres = Tally::default();
    let mut month_artists: Vec<Tally> = (0..12).map(|_| Tally::default()).collect();
    let mut years: Vec<i32> = Vec::new();
    let mut night = 0u32;
    // Album-Sitzungen: laufende Folge gleicher Alben.
    let mut album_plays_in_runs = 0usize;
    let mut run_key: Option<String> = None;
    let mut run_len = 0usize;

    for (i, row) in rows.iter().enumerate() {
        let lt = local_time(ctx.tz, row.played_at);
        let secs = row.listened_secs;
        total_secs += u64::from(secs);
        let d = days.entry(lt.day).or_default();
        d.0 += 1;
        d.1 += u64::from(secs);
        let m = &mut months[(lt.month - 1) as usize];
        m.0 += 1;
        m.1 += u64::from(secs);
        hours[lt.hour as usize] += 1;
        if lt.hour >= NIGHT_START_HOUR || lt.hour < NIGHT_END_HOUR {
            night += 1;
        }

        tracks.add(
            row.track_id.clone(),
            secs,
            || Acc { name: row.title.clone(), subtitle: row.artist.clone(), ..Default::default() },
            |_| {},
        );
        // Die NEUESTE Zeile liefert später den abspielbaren Titel (aktuellste
        // Metadaten).
        last_row_of_track.insert(row.track_id.clone(), i);

        add_artist(&mut artists, row);
        add_artist(&mut month_artists[(lt.month - 1) as usize], row);

        let akey = album_key(row);
        if let Some(k) = &akey {
            let name = non_empty(&row.album).unwrap_or("").to_owned();
            albums.add(
                k.clone(),
                secs,
                || Acc { name, subtitle: row.artist.clone(), ..Default::default() },
                |a| fill_missing(a, &row.album_id, &row.cover_art_id),
            );
        }
        if let Some(g) = non_empty(&row.genre) {
            genres.add(name_key(g), secs, || Acc { name: g.to_owned(), ..Default::default() }, |_| {});
        }
        if let Some(y) = row.year.filter(|y| (1900..=ctx.year).contains(y)) {
            years.push(y);
        }

        // Album-Sitzung fortsetzen oder abschließen.
        if akey.is_some() && akey == run_key {
            run_len += 1;
        } else {
            if run_len >= ALBUM_RUN {
                album_plays_in_runs += run_len;
            }
            run_key = akey;
            run_len = 1;
        }
    }
    if run_len >= ALBUM_RUN && run_key.is_some() {
        album_plays_in_runs += run_len;
    }

    let total_plays = rows.len() as u32;
    let listening_days = days.len() as u32;
    let enough_data = total_plays >= MIN_PLAYS && listening_days >= MIN_DAYS;

    // ---- stärkster Tag / Monat: mehr Hörzeit, dann mehr Wiedergaben, dann früher ----
    let mut top_day: Option<DayStat> = None;
    for (&day, &(plays, secs)) in &days {
        if top_day.as_ref().is_none_or(|t| (secs, plays) > (t.secs, t.plays)) {
            top_day = Some(DayStat { day: day_string(day), plays, secs });
        }
    }
    let months: Vec<MonthStat> = months
        .iter()
        .enumerate()
        .map(|(i, &(plays, secs))| MonthStat { month: i as u32 + 1, plays, secs })
        .collect();
    let mut top_month: Option<MonthStat> = None;
    for m in months.iter().filter(|m| m.plays > 0) {
        if top_month.as_ref().is_none_or(|t| (m.secs, m.plays) > (t.secs, t.plays)) {
            top_month = Some(m.clone());
        }
    }

    // ---- längste Serie: bei gleicher Länge die frühere ----
    let mut longest_streak: Option<Streak> = None;
    let mut run_start = 0i64;
    let mut prev: Option<i64> = None;
    for &day in days.keys() {
        if prev != Some(day - 1) {
            run_start = day;
        }
        prev = Some(day);
        let len = (day - run_start + 1) as u32;
        if longest_streak.as_ref().is_none_or(|s| len > s.days) {
            longest_streak = Some(Streak {
                days: len,
                first_day: day_string(run_start),
                last_day: day_string(day),
            });
        }
    }

    // ---- Bestenlisten ----
    let top_tracks: Vec<WrappedTrack> = tracks
        .ranked()
        .into_iter()
        .take(TOP_TRACKS)
        .map(|a| WrappedTrack {
            track: track_of(rows[last_row_of_track[&a.key]]),
            plays: a.plays,
            secs: a.secs,
        })
        .collect();
    let ranked_artists = artists.ranked();
    let monthly_artists: Vec<MonthArtists> = month_artists
        .iter()
        .enumerate()
        .filter(|(_, t)| t.len() > 0)
        .map(|(i, t)| MonthArtists { month: i as u32 + 1, artists: top_entries(t, MONTH_TOP) })
        .collect();

    // ---- neu entdeckt: im Zeitraum gehört, vorher nie ----
    let new_ranked: Vec<&Acc> =
        ranked_artists.iter().filter(|a| !ctx.known_artists.contains(&a.key)).collect();
    let new_artists_count = new_ranked.len() as u32;
    let new_artists: Vec<WrappedEntry> =
        new_ranked.into_iter().take(NEW_ARTISTS_SHOWN).cloned().map(entry).collect();

    let distinct_tracks = tracks.len() as u32;
    let listener = (enough_data && total_plays > 0).then(|| {
        listener_profile(
            total_plays,
            distinct_tracks,
            f64::from(night) / f64::from(total_plays),
            album_plays_in_runs as f64 / f64::from(total_plays),
        )
    });

    let (period_last_day, period_days) = if p.end > p.start {
        let first = local_time(ctx.tz, p.start).day;
        let last = local_time(ctx.tz, p.end - 1).day;
        (day_string(last), (last - first + 1) as u32)
    } else {
        (String::new(), 0)
    };

    YearInSound {
        year: ctx.year,
        period_start: p.start,
        period_end: p.end,
        period_last_day,
        period_days,
        is_final: p.is_final,
        generated_at: ctx.now,
        enough_data,
        min_plays: MIN_PLAYS,
        min_days: MIN_DAYS,
        total_plays,
        total_secs,
        listening_days,
        distinct_tracks,
        distinct_artists: ranked_artists.len() as u32,
        top_day,
        top_month,
        months,
        hours,
        top_tracks,
        top_artists: ranked_artists.iter().take(TOP_LIST).cloned().map(entry).collect(),
        top_albums: top_entries(&albums, TOP_LIST),
        top_genres: top_entries(&genres, TOP_LIST),
        monthly_artists,
        new_artists_count,
        new_artists,
        history_before: ctx.history_before,
        longest_streak,
        listening_age: listening_age(ctx.year, years),
        listener,
        radio: radio_summary(radio, p),
    }
}

/// Hör-Alter = (Jahr des Rückblicks − Median der Erscheinungsjahre) + 20.
///
/// Median statt Mittelwert: Ein paar Klassik-Aufnahmen von 1910 sollen das
/// Ergebnis nicht verzerren. Gezählt wird jede Wiedergabe (oft gehörte
/// Titel wiegen mehr). Bei gerader Anzahl gilt der untere der beiden
/// mittleren Werte – fest, damit das Ergebnis eindeutig ist. Jahre außerhalb
/// 1900..=Rückblick-Jahr gelten als Tag-Fehler und bleiben weg.
fn listening_age(year: i32, mut years: Vec<i32>) -> Option<ListeningAge> {
    if (years.len() as u32) < MIN_YEAR_PLAYS {
        return None;
    }
    years.sort_unstable();
    let median_year = years[(years.len() - 1) / 2];
    // Meistgehörtes Jahrzehnt; bei Gleichstand das frühere (BTreeMap
    // aufsteigend, ersetzt nur bei ECHT mehr).
    let mut decades: BTreeMap<i32, u32> = BTreeMap::new();
    for y in &years {
        *decades.entry(y - y.rem_euclid(10)).or_default() += 1;
    }
    let mut top_decade = (0, 0u32);
    for (&d, &n) in &decades {
        if n > top_decade.1 {
            top_decade = (d, n);
        }
    }
    Some(ListeningAge {
        age: (year - median_year + FORMATIVE_AGE).max(0) as u32,
        median_year,
        top_decade: top_decade.0,
        plays_with_year: years.len() as u32,
    })
}

/// Hörertyp nach den Regeln oben (Konstanten `*_SHARE`).
fn listener_profile(plays: u32, distinct: u32, night_share: f64, album_share: f64) -> ListenerProfile {
    let unique_share = f64::from(distinct) / f64::from(plays);
    let scores = [
        (ListenerKind::NightOwl, night_share / NIGHT_OWL_SHARE),
        (ListenerKind::AlbumListener, album_share / ALBUM_LISTENER_SHARE),
        (ListenerKind::Explorer, unique_share / EXPLORER_UNIQUE_SHARE),
        (ListenerKind::Repeater, (1.0 - unique_share) / REPEATER_REPEAT_SHARE),
    ];
    let mut kind = ListenerKind::AllRounder;
    let mut best = 1.0 - 1e-9; // „ab 1,0“ (Rundungsfehler der Division abfangen)
    for (k, s) in scores {
        if s > best {
            best = s;
            kind = k;
        }
    }
    ListenerProfile {
        kind,
        night_share,
        album_share,
        unique_share,
        plays_per_track: f64::from(plays) / f64::from(distinct.max(1)),
    }
}

/// Radio-Karte: meistgehörter Sender (mehr Zeit, dann Name A–Z, dann ID)
/// und Gesamtzeit. `None`, wenn im Zeitraum kein Radio lief.
fn radio_summary(rows: &[RadioListenRow], p: Period) -> Option<RadioSummary> {
    // station_id -> (Name, Sekunden). Name: der zuletzt gemeldete nicht-leere
    // (Sender können umbenannt werden).
    let mut stations: BTreeMap<&str, (String, u64)> = BTreeMap::new();
    let mut total = 0u64;
    for r in rows.iter().filter(|r| r.listened_at >= p.start && r.listened_at < p.end) {
        total += u64::from(r.secs);
        let s = stations.entry(r.station_id.as_str()).or_default();
        s.1 += u64::from(r.secs);
        if let Some(n) = non_empty(&r.station_name) {
            s.0 = n.to_owned();
        }
    }
    if total == 0 {
        return None;
    }
    let (id, (name, secs)) = stations
        .iter()
        .min_by(|a, b| {
            b.1 .1
                .cmp(&a.1 .1)
                .then_with(|| a.1 .0.to_lowercase().cmp(&b.1 .0.to_lowercase()))
                .then_with(|| a.0.cmp(b.0))
        })
        .expect("total > 0 heißt: mindestens ein Sender");
    Some(RadioSummary {
        top_station_id: (*id).to_owned(),
        top_station_name: if name.is_empty() { (*id).to_owned() } else { name.clone() },
        top_station_secs: *secs,
        total_secs: total,
        stations: stations.len() as u32,
    })
}

// ---------------------------------------------------------------------------
// Mit Datenbank
// ---------------------------------------------------------------------------

/// Rückblick laden oder rechnen (siehe `api::wrapped::year_in_sound`).
///
/// Gespeichert wird nur, wenn der Stichtag vorbei ist UND es etwas zu
/// zeigen gibt. Ein leeres Jahr zu speichern hätte keinen Nutzen, würde aber
/// ein später wiederhergestelltes Backup mit Verlauf dieses Jahres verdecken.
pub fn year_in_sound(year: i32, tz: &Tz, now: i64) -> Result<YearInSound> {
    if let Some(json) = db::year_review(year)? {
        // Lässt sich ein alter Stand nicht mehr lesen (Format geändert),
        // wird neu gerechnet – der Verlauf ist ja noch da.
        if let Ok(saved) = serde_json::from_str::<YearInSound>(&json) {
            return Ok(saved);
        }
    }
    let p = period(year, now, tz);
    let (rows, radio) = if p.end > p.start {
        (db::wrapped_plays(p.start, p.end)?, db::radio_listens(p.start, p.end)?)
    } else {
        (Vec::new(), Vec::new())
    };
    let (before, history_before) = db::artists_before(p.start)?;
    let known: HashSet<String> = before.iter().map(|a| name_key(a)).collect();
    let ctx = Context { year, period: p, tz, known_artists: &known, history_before, now };
    let result = compute(&ctx, &rows, &radio);
    if p.is_final && (result.total_plays > 0 || result.radio.is_some()) {
        db::save_year_review(year, &serde_json::to_string(&result)?)?;
    }
    Ok(result)
}

/// Auswählbare Jahre, neuestes zuerst: gespeicherte Rückblicke, Jahre mit
/// Verlauf im Zeitraum (1.1.–15.12.) und immer das laufende Jahr.
pub fn available_years(tz: &Tz, now: i64) -> Result<Vec<i32>> {
    let mut years: std::collections::BTreeSet<i32> = db::year_review_years()?.into_iter().collect();
    years.insert(local_year(tz, now));
    if let Some((min, max)) = db::listening_time_range()? {
        for y in local_year(tz, min)..=local_year(tz, max) {
            let p = period(y, now, tz);
            if p.end > p.start && db::has_listening_between(p.start, p.end)? {
                years.insert(y);
            }
        }
    }
    Ok(years.into_iter().rev().collect())
}

// ---------------------------------------------------------------------------
// Testdaten (Debug-Werkzeug)
// ---------------------------------------------------------------------------

/// Erfundene Bibliothek, falls die lokale Titel-Kopie leer ist: 10 Künstler
/// mit je 3 Alben zu 8 Titeln, Genres und Jahre gestreut.
fn synthetic_library() -> Vec<Track> {
    const GENRES: [&str; 6] = ["Indie", "Jazz", "Electronic", "Rock", "Hip-Hop", "Klassik"];
    let mut out = Vec::new();
    for a in 0..10u32 {
        for b in 0..3u32 {
            for t in 0..8u32 {
                let album_id = format!("nocturne-test-al-{a}-{b}");
                out.push(Track {
                    id: format!("nocturne-test-{a}-{b}-{t}"),
                    title: format!("Testtitel {}", t + 1),
                    artist: Some(format!("Testkünstler {}", a + 1)),
                    artist_id: Some(format!("nocturne-test-ar-{a}")),
                    album: Some(format!("Testalbum {}-{}", a + 1, b + 1)),
                    album_id: Some(album_id.clone()),
                    cover_art_id: None,
                    duration_secs: Some(150 + (a * 37 + b * 11 + t * 23) % 180),
                    track_number: Some(t + 1),
                    year: Some(1965 + (a * 6 + b * 2) % 60),
                    genre: Some(GENRES[(a as usize + b as usize) % GENRES.len()].to_owned()),
                    ..Default::default()
                });
            }
        }
    }
    out
}

/// Erzeugt `months` Monate Verlauf bis `now` (reine Funktion, fester Zufall
/// über `seed`). Bewusst „lebensnah“, damit alle Karten etwas zeigen:
///  - Lieblingstitel (Zipf-Verteilung: wenige sehr oft, viele selten)
///  - Album-Sitzungen (ganze Alben am Stück) neben gemischtem Hören
///  - Abende und einige Nächte, Pausentage (Serien reißen ab)
///  - übersprungene Titel (über 30 s, aber unter der Scrobble-Regel)
///  - neue Künstler, die erst im Lauf der Zeit dazukommen
///  - etwas Radio auf drei Sendern
pub fn generate_test_listening(
    now: i64,
    tz: &Tz,
    months: u32,
    library: &[Track],
    seed: u64,
) -> (Vec<(Track, u32, i64, bool)>, Vec<RadioListenRow>) {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut pool: Vec<Track> = if library.len() >= 30 { library.to_vec() } else { synthetic_library() };
    // Feste Ordnung, dann mischen: gleicher Seed = gleiche Daten.
    pool.sort_by(|a, b| a.id.cmp(&b.id));
    for i in (1..pool.len()).rev() {
        let j = rng.gen_range(0..=i);
        pool.swap(i, j);
    }
    pool.truncate(400);

    let today = tz.local(now).div_euclid(86_400);
    let total_days = i64::from(months.max(1)) * 30;
    let first_day = today - total_days + 1;
    // Etwa ein Drittel der Titel „gibt es“ erst ab einem späteren Tag ->
    // neu entdeckte Künstler im laufenden Jahr.
    let available_from: Vec<i64> = pool
        .iter()
        .map(|_| if rng.gen_bool(0.35) { first_day + rng.gen_range(0..total_days) } else { first_day })
        .collect();
    let weights: Vec<f64> = (0..pool.len()).map(|i| 1.0 / ((i + 1) as f64).powf(0.9)).collect();

    let mut plays = Vec::new();
    for day in first_day..=today {
        // Pausentage: etwa jeder siebte.
        if rng.gen_bool(0.14) {
            continue;
        }
        let sessions = rng.gen_range(1..=3);
        for _ in 0..sessions {
            // Startzeit: meist abends, manchmal morgens, gelegentlich nachts.
            let hour = match rng.gen_range(0..100) {
                0..=14 => rng.gen_range(0..3) + 22,
                15..=34 => rng.gen_range(7..10),
                35..=54 => rng.gen_range(12..17),
                _ => rng.gen_range(17..22),
            };
            let mut t = tz.utc_of_local(day * 86_400 + i64::from(hour) * 3_600 + rng.gen_range(0..3_600));
            let candidates: Vec<usize> =
                (0..pool.len()).filter(|&i| available_from[i] <= day).collect();
            if candidates.is_empty() {
                continue;
            }
            let pick = |rng: &mut StdRng| -> usize {
                let sum: f64 = candidates.iter().map(|&i| weights[i]).sum();
                let mut x = rng.gen_range(0.0..sum);
                for &i in &candidates {
                    x -= weights[i];
                    if x <= 0.0 {
                        return i;
                    }
                }
                *candidates.last().unwrap()
            };
            let queue: Vec<usize> = if rng.gen_bool(0.3) {
                // Album-Sitzung: Titel desselben Albums in Titelfolge.
                let seed_track = &pool[pick(&mut rng)];
                let mut album: Vec<usize> = (0..pool.len())
                    .filter(|&i| pool[i].album_id.is_some() && pool[i].album_id == seed_track.album_id)
                    .collect();
                album.sort_by_key(|&i| (pool[i].disc_number, pool[i].track_number));
                album.truncate(rng.gen_range(4..=10));
                album
            } else {
                (0..rng.gen_range(3..=12)).map(|_| pick(&mut rng)).collect()
            };
            for i in queue {
                let track = &pool[i];
                let duration = track.duration_secs.filter(|d| *d > 0).unwrap_or(210);
                // Jeder achte Titel wird nach 31–90 s übersprungen.
                let listened =
                    if rng.gen_bool(0.125) { rng.gen_range(31..=90).min(duration) } else { duration };
                t += i64::from(listened) + rng.gen_range(1..20);
                if t > now {
                    break;
                }
                if listened < MIN_SECS {
                    continue;
                }
                let counted = db::counts_as_scrobble(listened, track.duration_secs);
                plays.push((track.clone(), listened, t, counted));
            }
        }
    }
    plays.sort_by_key(|p| p.2);

    // Radio: an etwa jedem vierten Tag 20–90 Minuten auf einem von drei Sendern.
    const STATIONS: [(&str, &str); 3] =
        [("nocturne-test-radio-1", "Nachtfunk"), ("nocturne-test-radio-2", "Jazz Lounge"), ("nocturne-test-radio-3", "Klassik Radio Test")];
    let mut radio = Vec::new();
    for day in first_day..=today {
        if !rng.gen_bool(0.25) {
            continue;
        }
        // Sender 1 bevorzugt, damit es einen klaren Spitzenreiter gibt.
        let s = STATIONS[match rng.gen_range(0..10) {
            0..=5 => 0,
            6..=8 => 1,
            _ => 2,
        }];
        let at = tz.utc_of_local(day * 86_400 + 8 * 3_600 + rng.gen_range(0..36_000));
        if at > now {
            continue;
        }
        radio.push(RadioListenRow {
            station_id: s.0.to_owned(),
            station_name: Some(s.1.to_owned()),
            secs: rng.gen_range(20..=90) * 60,
            listened_at: at,
        });
    }
    (plays, radio)
}

/// Testdaten erzeugen und speichern (siehe `api::wrapped::debug_seed_year_in_sound`).
pub fn seed_test_data(months: u32, tz: &Tz, now: i64) -> Result<u32> {
    let library = db::library_tracks()?;
    // Seed aus der Zeit: Jeder Knopfdruck ergibt einen etwas anderen Verlauf.
    let (plays, radio) = generate_test_listening(now, tz, months.clamp(1, 36), &library, now as u64);
    db::insert_test_listening(&plays, &radio)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// UTC-Sekunden eines Zeitpunkts in Ortszeit (fester Versatz in Minuten).
    fn at(offset_min: i32, y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
        days_from_civil(y, mo, d) * 86_400 + i64::from(h * 3_600 + mi * 60 + s)
            - i64::from(offset_min) * 60
    }

    fn row(id: &str, artist: &str, album: &str, played_at: i64, secs: u32) -> WrappedPlayRow {
        WrappedPlayRow {
            id: 0,
            track_id: id.into(),
            title: format!("Titel {id}"),
            artist: Some(artist.into()),
            album: Some(album.into()),
            album_id: Some(format!("al-{album}")),
            played_at,
            listened_secs: secs,
            track_json: serde_json::to_string(&Track {
                id: id.into(),
                title: format!("Titel {id}"),
                artist: Some(artist.into()),
                ..Default::default()
            })
            .unwrap(),
            ..Default::default()
        }
    }

    struct Fixture {
        tz: Tz,
        known: HashSet<String>,
        history_before: bool,
    }

    impl Fixture {
        fn utc() -> Self {
            Fixture { tz: Tz::fixed(0), known: HashSet::new(), history_before: false }
        }

        fn run(&self, year: i32, now: i64, rows: &[WrappedPlayRow], radio: &[RadioListenRow]) -> YearInSound {
            let ctx = Context {
                year,
                period: period(year, now, &self.tz),
                tz: &self.tz,
                known_artists: &self.known,
                history_before: self.history_before,
                now,
            };
            compute(&ctx, rows, radio)
        }
    }

    /// Ein Zeitpunkt sicher nach dem Stichtag 2026.
    fn after_cutoff() -> i64 {
        at(0, 2027, 1, 10, 12, 0, 0)
    }

    #[test]
    fn calendar_round_trip() {
        for day in [-800_000i64, -1, 0, 1, 10_957, 20_454, 20_819, 2_932_896] {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day, "{day}");
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(civil_from_days(days_from_civil(2024, 12, 31) + 1), (2025, 1, 1));
        assert_eq!(day_string(days_from_civil(2026, 3, 7)), "2026-03-07");
    }

    #[test]
    fn period_bounds_in_local_time() {
        // Berlin im Winter: +60 min.
        let tz = Tz::fixed(60);
        let p = period(2026, at(60, 2027, 1, 1, 0, 0, 0), &tz);
        assert!(p.is_final);
        // 1.1. 00:00 Ortszeit = 31.12. 23:00 UTC.
        assert_eq!(p.start, at(60, 2026, 1, 1, 0, 0, 0));
        assert_eq!(p.start, at(0, 2025, 12, 31, 23, 0, 0));
        // Ende exklusiv = 16.12. 00:00 Ortszeit.
        assert_eq!(p.end, at(60, 2026, 12, 16, 0, 0, 0));

        // Vor dem Stichtag: bis einschließlich jetzt, nicht fest.
        let now = at(60, 2026, 12, 6, 15, 0, 0);
        let p = period(2026, now, &tz);
        assert!(!p.is_final);
        assert_eq!(p.end, now + 1);
        // Genau am 15.12. 23:59:59 noch offen, eine Sekunde später fest.
        assert!(!period(2026, at(60, 2026, 12, 15, 23, 59, 59), &tz).is_final);
        assert!(period(2026, at(60, 2026, 12, 16, 0, 0, 0), &tz).is_final);
        // Jahr in der Zukunft: leerer Zeitraum.
        let p = period(2030, now, &tz);
        assert_eq!(p.start, p.end);
    }

    #[test]
    fn plays_on_boundaries_count_exactly() {
        let fx = Fixture { tz: Tz::fixed(60), ..Fixture::utc() };
        let rows = [
            row("vorher", "A", "x", at(60, 2025, 12, 31, 23, 59, 59), 100), // Silvester -> nein
            row("start", "A", "x", at(60, 2026, 1, 1, 0, 0, 0), 100),       // 1.1. 0:00 -> ja
            row("ende", "A", "x", at(60, 2026, 12, 15, 23, 59, 59), 100),   // 15.12. -> ja
            row("danach", "A", "x", at(60, 2026, 12, 16, 0, 0, 0), 100),    // 16.12. -> nein
        ];
        let r = fx.run(2026, at(60, 2026, 12, 20, 0, 0, 0), &rows, &[]);
        let ids: Vec<_> = r.top_tracks.iter().map(|t| t.track.id.as_str()).collect();
        assert_eq!(r.total_plays, 2);
        assert!(ids.contains(&"start") && ids.contains(&"ende"));
        assert_eq!(r.period_last_day, "2026-12-15");
        assert_eq!(r.period_days, 349); // 1.1.–15.12. (kein Schaltjahr)
        assert!(r.is_final);
    }

    #[test]
    fn before_cutoff_counts_until_now() {
        let fx = Fixture::utc();
        let now = at(0, 2026, 6, 1, 12, 0, 0);
        let rows = [row("a", "A", "x", now - 10, 100), row("zukunft", "A", "x", now + 10, 100)];
        let r = fx.run(2026, now, &rows, &[]);
        assert_eq!(r.total_plays, 1);
        assert!(!r.is_final);
        assert_eq!(r.period_last_day, "2026-06-01");
        assert_eq!(r.period_days, 152);
    }

    #[test]
    fn counting_rule_more_than_30_seconds() {
        let fx = Fixture::utc();
        let t = at(0, 2026, 3, 1, 12, 0, 0);
        let rows = [
            row("kurz", "A", "x", t, 29),
            row("grenze", "A", "x", t + 1, 30), // gespeicherte 30 = über 30 000 ms
            row("lang", "A", "x", t + 2, 31),
        ];
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert_eq!(r.total_plays, 2);
        assert_eq!(r.total_secs, 61);
        assert!(r.top_tracks.iter().all(|t| t.track.id != "kurz"));
    }

    #[test]
    fn empty_year_and_too_little_data() {
        let fx = Fixture::utc();
        let r = fx.run(2026, after_cutoff(), &[], &[]);
        assert_eq!(r.total_plays, 0);
        assert!(!r.enough_data);
        assert!(r.top_day.is_none() && r.top_month.is_none() && r.longest_streak.is_none());
        assert!(r.top_tracks.is_empty() && r.radio.is_none() && r.listener.is_none());
        assert_eq!(r.months.len(), 12);
        assert_eq!(r.hours.len(), 24);

        // 24 Wiedergaben an 5 Tagen: eine zu wenig.
        let rows: Vec<_> = (0..MIN_PLAYS - 1)
            .map(|i| row(&format!("{i}"), "A", "x", at(0, 2026, 2, 1 + i % 5, 12, 0, i), 100))
            .collect();
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert!(!r.enough_data);
        assert!(r.listener.is_none());
        assert_eq!(r.min_plays, MIN_PLAYS);

        // 25 Wiedergaben, aber alle an 2 Tagen: auch zu wenig.
        let rows: Vec<_> = (0..MIN_PLAYS)
            .map(|i| row(&format!("{i}"), "A", "x", at(0, 2026, 2, 1 + i % 2, 12, 0, i), 100))
            .collect();
        assert!(!fx.run(2026, after_cutoff(), &rows, &[]).enough_data);

        // 25 an 3 Tagen: reicht.
        let rows: Vec<_> = (0..MIN_PLAYS)
            .map(|i| row(&format!("{i}"), "A", "x", at(0, 2026, 2, 1 + i % 3, 12, 0, i), 100))
            .collect();
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert!(r.enough_data);
        assert!(r.listener.is_some());
    }

    #[test]
    fn totals_top_day_and_month() {
        let fx = Fixture::utc();
        let rows = [
            row("a", "A", "x", at(0, 2026, 3, 2, 10, 0, 0), 600),
            row("b", "A", "x", at(0, 2026, 3, 2, 11, 0, 0), 600),
            row("c", "B", "y", at(0, 2026, 5, 9, 10, 0, 0), 900),
            row("d", "B", "y", at(0, 2026, 5, 10, 10, 0, 0), 120),
        ];
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert_eq!(r.total_secs, 2_220);
        assert_eq!(r.total_plays, 4);
        assert_eq!(r.listening_days, 3);
        // Tag: 2.3. mit 1200 s schlägt 9.5. mit 900 s.
        assert_eq!(r.top_day.as_ref().unwrap().day, "2026-03-02");
        assert_eq!(r.top_day.as_ref().unwrap().secs, 1_200);
        // Monat: März 1200 s gegen Mai 1020 s.
        assert_eq!(r.top_month.as_ref().unwrap().month, 3);
        assert_eq!(r.months[4].plays, 2);
        assert_eq!(r.months[4].secs, 1_020);
        assert_eq!(r.hours[10], 3);
        assert_eq!(r.distinct_tracks, 4);
        assert_eq!(r.distinct_artists, 2);
    }

    #[test]
    fn ties_are_deterministic() {
        let fx = Fixture::utc();
        // Zwei Tage mit gleicher Hörzeit und Anzahl -> der frühere.
        // Zwei Künstler mit gleichen Zahlen -> alphabetisch (ohne Groß/Klein).
        let rows = [
            row("1", "zeta", "z", at(0, 2026, 4, 2, 10, 0, 0), 100),
            row("2", "Alpha", "a", at(0, 2026, 4, 1, 10, 0, 0), 100),
        ];
        let mut sorted = rows.clone();
        sorted.sort_by_key(|r| r.played_at);
        let r = fx.run(2026, after_cutoff(), &sorted, &[]);
        assert_eq!(r.top_day.as_ref().unwrap().day, "2026-04-01");
        assert_eq!(r.top_artists[0].name, "Alpha");
        assert_eq!(r.top_artists[1].name, "zeta");
        // Gleiche Anzahl, aber mehr Hörzeit gewinnt vor dem Namen.
        let rows = [
            row("1", "Alpha", "a", at(0, 2026, 4, 1, 10, 0, 0), 100),
            row("2", "Beta", "b", at(0, 2026, 4, 1, 11, 0, 0), 200),
        ];
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert_eq!(r.top_artists[0].name, "Beta");
        assert_eq!(r.top_tracks[0].track.id, "2");
        // Gleich lange Serien: die frühere.
        let rows = [
            row("1", "A", "a", at(0, 2026, 1, 5, 10, 0, 0), 100),
            row("2", "A", "a", at(0, 2026, 1, 6, 10, 0, 0), 100),
            row("3", "A", "a", at(0, 2026, 2, 5, 10, 0, 0), 100),
            row("4", "A", "a", at(0, 2026, 2, 6, 10, 0, 0), 100),
        ];
        let s = fx.run(2026, after_cutoff(), &rows, &[]).longest_streak.unwrap();
        assert_eq!((s.days, s.first_day.as_str()), (2, "2026-01-05"));
        // Zweimal rechnen = zweimal dasselbe.
        assert_eq!(fx.run(2026, after_cutoff(), &rows, &[]), fx.run(2026, after_cutoff(), &rows, &[]));
    }

    #[test]
    fn top_lists_tracks_artists_albums_genres() {
        let fx = Fixture::utc();
        let mut rows = Vec::new();
        let mut t = at(0, 2026, 1, 3, 12, 0, 0);
        // 120 verschiedene Titel, Titel "0" am häufigsten.
        for i in 0..120 {
            let n = if i == 0 { 5 } else if i < 3 { 3 } else { 1 };
            for _ in 0..n {
                let mut r = row(&format!("{i}"), &format!("Artist {}", i % 7), &format!("Alb {}", i % 4), t, 200);
                r.genre = Some(if i % 2 == 0 { "Rock".into() } else { " rock ".into() });
                if i == 5 {
                    r.genre = Some("Jazz".into());
                }
                rows.push(r);
                t += 300;
            }
        }
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert_eq!(r.top_tracks.len(), 100);
        assert_eq!(r.top_tracks[0].track.id, "0");
        assert_eq!(r.top_tracks[0].plays, 5);
        // Abspielbarer Titel kommt aus dem gespeicherten JSON.
        assert_eq!(r.top_tracks[0].track.title, "Titel 0");
        assert_eq!(r.top_artists.len(), 7);
        assert_eq!(r.top_albums.len(), 4);
        assert_eq!(r.top_albums[0].subtitle.as_deref(), Some("Artist 0"));
        // "Rock" und " rock " sind ein Genre; Name wie zuerst gesehen.
        assert_eq!(r.top_genres[0].name, "Rock");
        assert_eq!(r.top_genres.len(), 2);
        assert_eq!(r.top_genres[1].name, "Jazz");
    }

    #[test]
    fn broken_json_still_gives_playable_track() {
        let fx = Fixture::utc();
        let mut r0 = row("x", "A", "a", at(0, 2026, 1, 3, 12, 0, 0), 100);
        r0.track_json = "kaputt".into();
        r0.year = Some(1999);
        let r = fx.run(2026, after_cutoff(), &[r0], &[]);
        let t = &r.top_tracks[0].track;
        assert_eq!((t.id.as_str(), t.title.as_str(), t.year), ("x", "Titel x", Some(1999)));
    }

    #[test]
    fn monthly_top_five_artists() {
        let fx = Fixture::utc();
        let mut rows = Vec::new();
        for (month, artists) in [(1u32, 7u32), (3, 2)] {
            for a in 0..artists {
                // Künstler a wird (a + 1)-mal gehört -> der letzte ist oben.
                for k in 0..=a {
                    rows.push(row(
                        &format!("{month}-{a}-{k}"),
                        &format!("K{a}"),
                        "x",
                        at(0, 2026, month, 10, 10, a, k),
                        100,
                    ));
                }
            }
        }
        rows.sort_by_key(|r| r.played_at);
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert_eq!(r.monthly_artists.len(), 2); // Februar fehlt (nichts gehört)
        assert_eq!(r.monthly_artists[0].month, 1);
        assert_eq!(r.monthly_artists[0].artists.len(), 5);
        assert_eq!(r.monthly_artists[0].artists[0].name, "K6");
        assert_eq!(r.monthly_artists[1].month, 3);
        assert_eq!(r.monthly_artists[1].artists[0].name, "K1");
    }

    #[test]
    fn newly_discovered_artists() {
        let mut fx = Fixture::utc();
        fx.known = ["alt", "björk"].iter().map(|s| name_key(s)).collect();
        fx.history_before = true;
        let t = at(0, 2026, 2, 1, 12, 0, 0);
        let rows = [
            row("1", "Alt", "a", t, 100),
            row("2", "BJÖRK", "b", t + 1, 100), // Unicode-Kleinschreibung
            row("3", "Neu", "c", t + 2, 100),
            row("4", "Neu", "c", t + 3, 100),
            row("5", "Auch neu", "d", t + 4, 100),
        ];
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        assert_eq!(r.new_artists_count, 2);
        assert_eq!(r.new_artists[0].name, "Neu");
        assert_eq!(r.new_artists[1].name, "Auch neu");
        assert!(r.history_before);
    }

    #[test]
    fn longest_streak_over_month_boundary() {
        let fx = Fixture::utc();
        let days = [(1, 30), (1, 31), (2, 1), (2, 2), (2, 4), (3, 1)];
        let rows: Vec<_> = days
            .iter()
            .enumerate()
            .map(|(i, &(m, d))| row(&format!("{i}"), "A", "a", at(0, 2026, m, d, 12, 0, 0), 100))
            .collect();
        let s = fx.run(2026, after_cutoff(), &rows, &[]).longest_streak.unwrap();
        assert_eq!(s.days, 4);
        assert_eq!(s.first_day, "2026-01-30");
        assert_eq!(s.last_day, "2026-02-02");
    }

    #[test]
    fn local_time_decides_day_and_hour() {
        // 23:30 UTC am 1.3. ist in Berlin (+60) schon 0:30 am 2.3.
        let fx = Fixture { tz: Tz::fixed(60), ..Fixture::utc() };
        let r = fx.run(2026, after_cutoff(), &[row("a", "A", "a", at(0, 2026, 3, 1, 23, 30, 0), 100)], &[]);
        assert_eq!(r.top_day.unwrap().day, "2026-03-02");
        assert_eq!(r.hours[0], 1);

        // Sommerzeit: Ab 29.3. gilt +120. Ein Titel um 0:30 Ortszeit im Juli
        // liegt am selben Tag, nicht am Vortag (das wäre der Fehler mit nur
        // einem Versatz).
        let switch = at(0, 2026, 3, 29, 1, 0, 0);
        let tz = Tz::new(&[
            TzOffset { from_utc: i64::MIN, offset_minutes: 60 },
            TzOffset { from_utc: switch, offset_minutes: 120 },
            TzOffset { from_utc: at(0, 2026, 10, 25, 1, 0, 0), offset_minutes: 60 },
        ]);
        let fx = Fixture { tz, ..Fixture::utc() };
        let july = at(120, 2026, 7, 10, 0, 30, 0);
        let r = fx.run(2026, after_cutoff(), &[row("a", "A", "a", july, 100)], &[]);
        assert_eq!(r.top_day.unwrap().day, "2026-07-10");
        assert_eq!(r.hours[0], 1);
        // Und der Zeitraum beginnt trotzdem mit Winterzeit (+60).
        assert_eq!(r.period_start, at(60, 2026, 1, 1, 0, 0, 0));
    }

    #[test]
    fn listening_age_from_release_years() {
        assert_eq!(listening_age(2026, vec![1990; 9]), None); // zu wenige
        let mut years = vec![1990; 6];
        years.extend([2020, 2021, 2022, 1890, 1970]); // 1890 ist kein gültiges Jahr …
        years.retain(|y| (1900..=2026).contains(y)); // … und fliegt wie in compute raus
        let a = listening_age(2026, years).unwrap();
        assert_eq!(a.median_year, 1990);
        assert_eq!(a.age, 2026 - 1990 + 20);
        assert_eq!(a.top_decade, 1990);
        assert_eq!(a.plays_with_year, 10);
        // Gerade Anzahl: unterer Mittelwert. Gleichstand Jahrzehnte: das frühere.
        let a = listening_age(2026, [vec![1985; 5], vec![2005; 5]].concat()).unwrap();
        assert_eq!(a.median_year, 1985);
        assert_eq!(a.top_decade, 1980);

        // In compute: Jahr aus der Spalte, unplausible fallen raus.
        let fx = Fixture::utc();
        let rows: Vec<_> = (0..12)
            .map(|i| {
                let mut r = row(&format!("{i}"), "A", "a", at(0, 2026, 1, 3, 12, 0, i), 100);
                r.year = Some(if i == 0 { 2099 } else { 2016 });
                r
            })
            .collect();
        let a = fx.run(2026, after_cutoff(), &rows, &[]).listening_age.unwrap();
        assert_eq!((a.median_year, a.age, a.plays_with_year), (2016, 30, 11));
    }

    /// Hilfe: 30 Wiedergaben über 5 Tage, die Felder setzt `f`.
    fn profile_rows(f: impl Fn(u32, &mut WrappedPlayRow)) -> Vec<WrappedPlayRow> {
        let mut rows: Vec<_> = (0..30u32)
            .map(|i| {
                let mut r = row(&format!("{i}"), "A", &format!("al{i}"), at(0, 2026, 2, 1 + i % 5, 14, 0, i), 100);
                f(i, &mut r);
                r
            })
            .collect();
        rows.sort_by_key(|r| r.played_at);
        rows
    }

    fn kind(rows: &[WrappedPlayRow]) -> ListenerKind {
        Fixture::utc().run(2026, after_cutoff(), rows, &[]).listener.unwrap().kind
    }

    #[test]
    fn listener_types() {
        // Alles verschieden, tagsüber, keine Alben am Stück -> Entdecker.
        assert_eq!(kind(&profile_rows(|_, _| {})), ListenerKind::Explorer);

        // Nachts (23 Uhr): Nachteule schlägt Entdecker? Nachteule 100 % / 30 %
        // = 3,3 Punkte, Entdecker 100 % / 80 % = 1,25 -> Nachteule.
        assert_eq!(
            kind(&profile_rows(|i, r| r.played_at = at(0, 2026, 2, 1 + i % 5, 23, 0, i))),
            ListenerKind::NightOwl
        );

        // Immer dieselben 3 Titel -> Wiederholer.
        assert_eq!(
            kind(&profile_rows(|i, r| r.track_id = format!("{}", i % 3))),
            ListenerKind::Repeater
        );

        // Ganze Alben am Stück (je 6 Titel eines Albums direkt hintereinander,
        // verschiedene Titel) -> Album-Hörer (100 % / 50 % = 2 > 1,25).
        let rows: Vec<_> = (0..30u32)
            .map(|i| {
                let mut r = row(&format!("{i}"), "A", "x", at(0, 2026, 2, 1 + i / 6, 14, 0, i), 100);
                r.album_id = Some(format!("al{}", i / 6));
                r
            })
            .collect();
        let p = Fixture::utc().run(2026, after_cutoff(), &rows, &[]).listener.unwrap();
        assert_eq!(p.kind, ListenerKind::AlbumListener);
        assert!((p.album_share - 1.0).abs() < 1e-9);

        // Unterbrochene Folgen (3 am Stück) zählen nicht als Album-Sitzung.
        let rows: Vec<_> = (0..30u32)
            .map(|i| {
                let mut r = row(&format!("{}", i % 15), "A", "x", at(0, 2026, 2, 1 + i % 5, 14, 0, i), 100);
                r.album_id = Some(format!("al{}", (i / 3) % 2));
                r
            })
            .collect();
        let p = Fixture::utc().run(2026, after_cutoff(), &rows, &[]).listener.unwrap();
        assert_eq!(p.album_share, 0.0);
        // 15 verschiedene bei 30 Wiedergaben: weder Entdecker (50 % < 80 %)
        // noch Wiederholer (50 % < 60 %) -> Allrounder.
        assert_eq!(p.kind, ListenerKind::AllRounder);
        assert!((p.plays_per_track - 2.0).abs() < 1e-9);
    }

    #[test]
    fn radio_card_only_with_radio_and_separate_from_music() {
        let fx = Fixture::utc();
        let t = at(0, 2026, 4, 1, 12, 0, 0);
        let music = [row("a", "A", "a", t, 100)];
        let r = fx.run(2026, after_cutoff(), &music, &[]);
        assert!(r.radio.is_none());

        let radio = [
            RadioListenRow { station_id: "s1".into(), station_name: Some("Eins".into()), secs: 3_000, listened_at: t },
            RadioListenRow { station_id: "s2".into(), station_name: Some("Zwei".into()), secs: 2_000, listened_at: t + 5 },
            RadioListenRow { station_id: "s2".into(), station_name: Some("Zwei neu".into()), secs: 1_500, listened_at: t + 9 },
            // Außerhalb des Zeitraums: zählt nicht.
            RadioListenRow { station_id: "s1".into(), station_name: None, secs: 9_999, listened_at: at(0, 2026, 12, 20, 0, 0, 0) },
        ];
        let r = fx.run(2026, after_cutoff(), &music, &radio);
        let radio_card = r.radio.unwrap();
        assert_eq!(radio_card.top_station_id, "s2");
        assert_eq!(radio_card.top_station_name, "Zwei neu"); // neuester Name
        assert_eq!(radio_card.top_station_secs, 3_500);
        assert_eq!(radio_card.total_secs, 6_500);
        assert_eq!(radio_card.stations, 2);
        // Musik-Minuten und Top-Listen bleiben unberührt.
        assert_eq!(r.total_secs, 100);
        assert_eq!(r.total_plays, 1);

        // Gleichstand Sender: Name A–Z; ohne Namen zeigt die Karte die ID.
        let radio = [
            RadioListenRow { station_id: "b".into(), station_name: Some("Beta".into()), secs: 60, listened_at: t },
            RadioListenRow { station_id: "a".into(), station_name: None, secs: 60, listened_at: t },
        ];
        let card = fx.run(2026, after_cutoff(), &[], &radio).radio.unwrap();
        assert_eq!(card.top_station_name, "a");
    }

    #[test]
    fn result_survives_json_round_trip() {
        // Gespeicherte Rückblicke werden als JSON abgelegt; sie müssen
        // unverändert zurückkommen.
        let fx = Fixture::utc();
        let rows = profile_rows(|_, _| {});
        let r = fx.run(2026, after_cutoff(), &rows, &[]);
        let back: YearInSound = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn test_data_generator_fills_every_card() {
        let tz = Tz::fixed(60);
        let now = at(60, 2026, 12, 6, 20, 0, 0);
        let (plays, radio) = generate_test_listening(now, &tz, 14, &[], 7);
        assert!(plays.len() > 1_000, "{}", plays.len());
        assert!(plays.iter().all(|p| p.2 <= now && p.1 >= MIN_SECS));
        assert!(plays.iter().any(|p| !p.3), "übersprungene Titel fehlen");
        assert!(!radio.is_empty());
        // Gleicher Seed -> gleiche Daten.
        assert_eq!(generate_test_listening(now, &tz, 14, &[], 7).0.len(), plays.len());

        // Daraus gerechnet: alle Karten haben Inhalt.
        let rows: Vec<WrappedPlayRow> = plays
            .iter()
            .enumerate()
            .map(|(i, (t, secs, at, _))| WrappedPlayRow {
                id: i as i64,
                track_id: t.id.clone(),
                title: t.title.clone(),
                artist: t.artist.clone(),
                artist_id: t.artist_id.clone(),
                album: t.album.clone(),
                album_id: t.album_id.clone(),
                genre: t.genre.clone(),
                year: t.year.map(|y| y as i32),
                played_at: *at,
                listened_secs: *secs,
                track_json: serde_json::to_string(t).unwrap(),
                ..Default::default()
            })
            .collect();
        let p = period(2026, now, &tz);
        let known: HashSet<String> = rows
            .iter()
            .filter(|r| r.played_at < p.start)
            .filter_map(|r| r.artist.as_deref().map(name_key))
            .collect();
        let ctx = Context { year: 2026, period: p, tz: &tz, known_artists: &known, history_before: true, now };
        let r = compute(&ctx, &rows, &radio);
        assert!(r.enough_data);
        assert_eq!(r.top_tracks.len(), 100);
        assert!(r.top_genres.len() >= 3);
        assert!(r.monthly_artists.len() >= 11);
        assert!(r.longest_streak.as_ref().unwrap().days >= 2);
        assert!(r.listening_age.is_some());
        assert!(r.listener.is_some());
        assert!(r.radio.is_some());
    }

    /// Mit echter (In-Memory-)Datenbank: Rückblick nach dem Stichtag wird
    /// gespeichert und bleibt danach unverändert, auch wenn sich der Verlauf
    /// ändert; vorher wird nichts gespeichert. Dazu die Jahresauswahl.
    #[test]
    fn saved_after_cutoff_and_years_selectable() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        let tz = Tz::fixed(0);
        let track = |id: &str, artist: &str| Track {
            id: id.into(),
            title: id.into(),
            artist: Some(artist.into()),
            genre: Some("Pop".into()),
            year: Some(2001),
            ..Default::default()
        };
        // 2025: zwei Wiedergaben (eine davon nur für den Rückblick).
        db::record_play(&track("a", "Alt"), 200, at(0, 2025, 5, 1, 12, 0, 0), true).unwrap();
        db::record_play(&track("b", "Alt"), 40, at(0, 2025, 5, 2, 12, 0, 0), false).unwrap();
        // 2026: eine Wiedergabe von einem neuen Künstler.
        db::record_play(&track("c", "Neu"), 200, at(0, 2026, 2, 1, 12, 0, 0), true).unwrap();

        // Während 2026 (vor dem Stichtag): 2025 ist fest, 2026 läuft.
        let now = at(0, 2026, 12, 6, 12, 0, 0);
        assert_eq!(available_years(&tz, now).unwrap(), [2026, 2025]);
        let r25 = year_in_sound(2025, &tz, now).unwrap();
        assert!(r25.is_final);
        assert_eq!(r25.total_plays, 2);
        assert!(db::year_review(2025).unwrap().is_some());
        let r26 = year_in_sound(2026, &tz, now).unwrap();
        assert!(!r26.is_final);
        assert_eq!(db::year_review(2026).unwrap(), None); // vor dem Stichtag nie speichern
        assert_eq!(r26.new_artists_count, 1);
        assert!(r26.history_before);

        // Später kommt (z. B. durch ein zurückgespieltes Gerät) noch etwas
        // für 2025 dazu: Der gespeicherte Rückblick bleibt, wie er war.
        db::record_play(&track("d", "Alt"), 200, at(0, 2025, 6, 1, 12, 0, 0), true).unwrap();
        assert_eq!(year_in_sound(2025, &tz, now).unwrap(), r25);

        // Nach dem Stichtag 2026: wird gespeichert; Wiedergaben nach dem
        // 15.12. ändern nichts mehr.
        let later = at(0, 2026, 12, 20, 12, 0, 0);
        db::record_play(&track("e", "Neu"), 200, at(0, 2026, 12, 18, 12, 0, 0), true).unwrap();
        let fin = year_in_sound(2026, &tz, later).unwrap();
        assert!(fin.is_final);
        assert_eq!(fin.total_plays, 1);
        assert!(db::year_review(2026).unwrap().is_some());

        // Ein unlesbarer gespeicherter Stand wird neu gerechnet und ersetzt.
        db::save_year_review(2026, "{kaputt").unwrap();
        assert_eq!(year_in_sound(2026, &tz, later).unwrap().total_plays, 1);

        // Leeres, abgelaufenes Jahr wird nicht gespeichert.
        let empty = year_in_sound(2020, &tz, later).unwrap();
        assert_eq!(empty.total_plays, 0);
        assert_eq!(db::year_review(2020).unwrap(), None);

        // Radio allein macht ein Jahr auswählbar.
        db::record_radio_listen(&RadioListenRow {
            station_id: "s".into(),
            station_name: Some("S".into()),
            secs: 60,
            listened_at: at(0, 2023, 3, 3, 3, 3, 3),
        })
        .unwrap();
        assert_eq!(available_years(&tz, later).unwrap(), [2026, 2025, 2023]);
        let r23 = year_in_sound(2023, &tz, later).unwrap();
        assert_eq!((r23.total_plays, r23.radio.unwrap().total_secs), (0, 60));
    }

    #[test]
    fn seeding_writes_and_clears_test_data() {
        let _lock = db::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::open_in_memory().unwrap();
        let tz = Tz::fixed(60);
        let now = at(60, 2026, 12, 6, 20, 0, 0);
        let n = seed_test_data(3, &tz, now).unwrap();
        assert!(n > 100);
        let r = year_in_sound(2026, &tz, now).unwrap();
        assert!(r.enough_data);
        assert!(r.top_tracks[0].track.id.starts_with("nocturne-test-"));
        assert_eq!(db::clear_test_listening().unwrap(), n);
        assert_eq!(year_in_sound(2026, &tz, now).unwrap().total_plays, 0);
    }
}
