//! Rechenkern für das Bearbeiten von Server-Playlists (Entfernen,
//! Verschieben, Prüfen auf fremde Änderungen).
//!
//! WARUM eigene, reine Funktionen? Die vier Server-Arten bearbeiten Playlists
//! sehr verschieden:
//!  - Subsonic kennt nur "Titel an Position X entfernen" und "ganze Liste
//!    ersetzen", aber kein Verschieben.
//!  - Jellyfin/Emby und Plex arbeiten mit EINTRAGS-IDs (ein Titel kann
//!    mehrfach in einer Playlist stehen; jede Stelle hat eine eigene ID).
//!  - Plex verschiebt "hinter Eintrag Y", Jellyfin "an Position X".
//!
//! Die Umrechnung (Positionen -> Eintrags-IDs, neue Reihenfolge, "hinter
//! wem landet der Titel?") passiert hier, ohne Netz und deshalb testbar.
//! Die Adapter schicken danach nur noch fertige Anfragen.

use anyhow::{bail, Result};

/// Ein Eintrag einer Server-Playlist.
///
/// `entry_id` ist die Kennung DIESER Stelle in der Playlist (Jellyfin
/// `PlaylistItemId`, Plex `playlistItemID`). Subsonic hat keine; dort steht
/// die Position als Text, damit alle Adapter denselben Typ benutzen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistEntry {
    pub track_id: String,
    pub entry_id: String,
}

/// Prüft, ob die Playlist am Server noch so aussieht, wie die App sie zeigt.
///
/// WARUM? Alle Bearbeitungen arbeiten mit Positionen aus der Anzeige. Hat
/// jemand die Playlist inzwischen anders verändert (zweites Gerät, Web-
/// Oberfläche), würde "entferne Position 3" sonst den falschen Titel treffen.
/// Lieber eine klare Meldung und neu laden als still Daten verlieren.
pub fn check_unchanged(entries: &[PlaylistEntry], expected: &[String]) -> Result<()> {
    let same = entries.len() == expected.len()
        && entries.iter().zip(expected).all(|(e, id)| &e.track_id == id);
    if !same {
        bail!("Die Playlist wurde inzwischen an anderer Stelle geändert – bitte neu laden");
    }
    Ok(())
}

/// Sortiert Positionen, entfernt doppelte und prüft, dass alle gültig sind.
pub fn valid_indices(indices: &[u32], len: usize) -> Result<Vec<u32>> {
    let mut out: Vec<u32> = indices.to_vec();
    out.sort_unstable();
    out.dedup();
    if out.iter().any(|&i| i as usize >= len) {
        bail!("Ungültige Position in der Playlist");
    }
    Ok(out)
}

/// Eintrags-IDs zu den (gültigen) Positionen.
pub fn entry_ids(entries: &[PlaylistEntry], indices: &[u32]) -> Vec<String> {
    indices.iter().filter_map(|&i| entries.get(i as usize)).map(|e| e.entry_id.clone()).collect()
}

/// Liste ohne die angegebenen Positionen.
pub fn apply_remove<T: Clone>(items: &[T], indices: &[u32]) -> Vec<T> {
    items
        .iter()
        .enumerate()
        .filter(|(i, _)| !indices.contains(&(*i as u32)))
        .map(|(_, t)| t.clone())
        .collect()
}

/// Verschiebt den Eintrag an `from` so, dass er danach an Position `to`
/// steht (`to` zählt in der Liste NACH dem Herausnehmen, wie bei
/// `Vec::remove` + `Vec::insert`).
pub fn apply_move<T: Clone>(items: &[T], from: u32, to: u32) -> Result<Vec<T>> {
    let (from, to) = (from as usize, to as usize);
    if from >= items.len() || to >= items.len() {
        bail!("Ungültige Position in der Playlist");
    }
    let mut out = items.to_vec();
    let item = out.remove(from);
    out.insert(to, item);
    Ok(out)
}

/// Verschiebt mehrere Einträge gesammelt an den Anfang (`to_top`) oder ans
/// Ende. Ihre Reihenfolge untereinander bleibt erhalten.
pub fn apply_move_block<T: Clone>(items: &[T], indices: &[u32], to_top: bool) -> Vec<T> {
    let picked: Vec<T> = indices.iter().filter_map(|&i| items.get(i as usize)).cloned().collect();
    let rest = apply_remove(items, indices);
    if to_top {
        picked.into_iter().chain(rest).collect()
    } else {
        rest.into_iter().chain(picked).collect()
    }
}

/// Plex verschiebt "hinter Eintrag Y" statt "an Position X". Liefert die
/// Eintrags-ID des neuen Vorgängers; `None` heißt "ganz nach oben".
pub fn plex_move_after(entries: &[PlaylistEntry], from: u32, to: u32) -> Result<Option<String>> {
    let moved = apply_move(entries, from, to)?;
    Ok(if to == 0 { None } else { Some(moved[to as usize - 1].entry_id.clone()) })
}

// ---------------------------------------------------------------------------
// Inhalt ersetzen OHNE "erst alles löschen"
// ---------------------------------------------------------------------------
//
// WARUM? Früher hieß "Inhalt ersetzen" bei Jellyfin/Emby und Plex: alle
// Einträge löschen, dann neu anfügen. Reißt dazwischen die Verbindung ab
// (Funkloch, App beendet), ist die Playlist leer oder halb – der Nutzer
// verliert seine Playlist. Jetzt geht es in drei Schritten, und nach JEDEM
// einzelnen Server-Aufruf ist die Playlist vollständig:
//  1. fehlende Titel anhängen (die Playlist wird nur größer),
//  2. nur die Einträge löschen, die im Ziel nicht mehr vorkommen,
//  3. umsortieren mit einzelnen "Verschieben"-Aufrufen (ändert nur die Folge).
// Nebenbei spart das Akku und Daten: Ist nichts anders, geht keine einzige
// schreibende Anfrage raus (früher: jedes Mal alles löschen und neu senden).

/// Was beim Angleichen an eine Ziel-Titelliste hinzukommt und wegfällt.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncPlan {
    /// Titel-IDs, die angehängt werden müssen (in Ziel-Reihenfolge).
    pub add: Vec<String>,
    /// Eintrags-IDs, die im Ziel nicht mehr vorkommen.
    pub remove: Vec<String>,
}

/// Ordnet Ziel-Titel den vorhandenen Einträgen zu. Ergebnis je Zielposition:
/// der Index des passenden Eintrags oder `None` (Titel fehlt noch).
///
/// Steht ein Titel mehrfach in der Playlist, werden die Einträge in ihrer
/// jetzigen Reihenfolge vergeben – so wandert beim reinen Umsortieren nichts
/// unnötig hin und her.
fn match_target(entries: &[PlaylistEntry], target: &[String]) -> (Vec<Option<usize>>, Vec<bool>) {
    use std::collections::{HashMap, VecDeque};
    let mut free: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        free.entry(e.track_id.as_str()).or_default().push_back(i);
    }
    let mut used = vec![false; entries.len()];
    let matched = target
        .iter()
        .map(|t| {
            let i = free.get_mut(t.as_str()).and_then(VecDeque::pop_front)?;
            used[i] = true;
            Some(i)
        })
        .collect();
    (matched, used)
}

/// Plant Schritt 1 und 2 (anhängen, gezielt löschen).
pub fn sync_plan(entries: &[PlaylistEntry], target: &[String]) -> SyncPlan {
    let (matched, used) = match_target(entries, target);
    SyncPlan {
        add: target.iter().zip(&matched).filter(|(_, m)| m.is_none()).map(|(t, _)| t.clone()).collect(),
        remove: entries.iter().zip(&used).filter(|(_, u)| !**u).map(|(e, _)| e.entry_id.clone()).collect(),
    }
}

/// Ein einzelnes "Verschieben" am Server. Beide Schreibweisen sind dabei,
/// weil die Server verschieden zählen:
/// - `to`: Zielposition wie bei `Vec::remove` + `Vec::insert` (Jellyfin/Emby),
/// - `after`: Eintrags-ID des neuen Vorgängers, `None` = ganz nach oben (Plex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderStep {
    pub entry_id: String,
    pub to: u32,
    pub after: Option<String>,
}

/// Plant Schritt 3: möglichst wenige Verschiebungen, nach denen die Einträge
/// in der Folge von `target` stehen.
///
/// Verfahren: Die längste Teilfolge, die schon richtig sortiert ist, bleibt
/// stehen (LIS); nur die übrigen Einträge werden einzeln hinter ihren
/// Ziel-Vorgänger gesetzt. WARUM nicht einfach "jede Position der Reihe nach
/// richtig machen"? Ein einziger Titel von oben nach unten kostete dann
/// n−1 Anfragen statt einer (Akku, Daten, mehr Gelegenheiten für Abbrüche).
///
/// Einträge, die im Ziel nicht vorkommen (z. B. weil der Server ein
/// Anhängen verweigert hat), bleiben in ihrer Folge am Ende. Jeder Schritt
/// verändert nur die Reihenfolge – bricht es mittendrin ab, fehlt nichts.
///
/// Fehler nur, wenn Eintrags-IDs doppelt sind: Dann ließe sich nicht sagen,
/// WELCHER Eintrag gemeint ist, und ein falscher Aufruf wäre möglich.
pub fn reorder_steps(entries: &[PlaylistEntry], target: &[String]) -> Result<Vec<ReorderStep>> {
    let mut seen = std::collections::HashSet::new();
    if !entries.iter().all(|e| seen.insert(e.entry_id.as_str())) {
        bail!("Der Server liefert keine eindeutigen Eintrags-IDs – Reihenfolge nicht geändert");
    }
    // Gewünschte Folge als Indizes in `entries`.
    let (matched, used) = match_target(entries, target);
    let mut desired: Vec<usize> = matched.into_iter().flatten().collect();
    desired.extend((0..entries.len()).filter(|&i| !used[i]));

    // Längste aufsteigende Teilfolge der heutigen Positionen = darf bleiben.
    let keep = longest_increasing(&desired);

    let mut working: Vec<usize> = (0..entries.len()).collect();
    let mut steps = Vec::new();
    for (k, &idx) in desired.iter().enumerate() {
        if keep[k] {
            continue;
        }
        let from = working.iter().position(|&w| w == idx).expect("Eintrag fehlt in Arbeitsliste");
        working.remove(from);
        let (to, after) = match k {
            0 => (0, None),
            _ => {
                let prev = desired[k - 1];
                let p = working.iter().position(|&w| w == prev).expect("Vorgänger fehlt in Arbeitsliste");
                (p + 1, Some(entries[prev].entry_id.clone()))
            }
        };
        working.insert(to, idx);
        steps.push(ReorderStep { entry_id: entries[idx].entry_id.clone(), to: to as u32, after });
    }
    Ok(steps)
}

/// Markiert die Elemente einer längsten streng aufsteigenden Teilfolge
/// (O(n log n), Geduldssortierung mit Rückverweisen).
fn longest_increasing(values: &[usize]) -> Vec<bool> {
    // tails[l] = Index (in `values`) des kleinsten Endwerts einer Folge der Länge l+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; values.len()];
    for (i, &v) in values.iter().enumerate() {
        let pos = tails.partition_point(|&t| values[t] < v);
        prev[i] = pos.checked_sub(1).map(|p| tails[p]);
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }
    let mut keep = vec![false; values.len()];
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        keep[i] = true;
        cur = prev[i];
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(track: &str, entry: &str) -> PlaylistEntry {
        PlaylistEntry { track_id: track.into(), entry_id: entry.into() }
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn detects_changes_made_elsewhere() {
        let entries = [e("a", "1"), e("b", "2")];
        assert!(check_unchanged(&entries, &ids(&["a", "b"])).is_ok());
        assert!(check_unchanged(&entries, &ids(&["b", "a"])).is_err());
        assert!(check_unchanged(&entries, &ids(&["a"])).is_err());
    }

    #[test]
    fn indices_are_sorted_deduplicated_and_checked() {
        assert_eq!(valid_indices(&[3, 1, 3], 4).unwrap(), [1, 3]);
        assert!(valid_indices(&[4], 4).is_err());
    }

    #[test]
    fn remove_hits_the_right_duplicates() {
        // Derselbe Titel zweimal: Nur die gewählte Stelle verschwindet.
        let entries = [e("a", "x1"), e("b", "x2"), e("a", "x3")];
        assert_eq!(entry_ids(&entries, &[2]), ["x3"]);
        assert_eq!(apply_remove(&ids(&["a", "b", "a"]), &[2]), ids(&["a", "b"]));
    }

    #[test]
    fn move_single_and_block() {
        let list = ids(&["a", "b", "c", "d"]);
        assert_eq!(apply_move(&list, 0, 2).unwrap(), ids(&["b", "c", "a", "d"]));
        assert_eq!(apply_move(&list, 3, 0).unwrap(), ids(&["d", "a", "b", "c"]));
        assert!(apply_move(&list, 4, 0).is_err());
        assert_eq!(apply_move_block(&list, &[1, 3], true), ids(&["b", "d", "a", "c"]));
        assert_eq!(apply_move_block(&list, &[0, 2], false), ids(&["b", "d", "a", "c"]));
    }

    #[test]
    fn plex_after_is_the_new_predecessor() {
        let entries = [e("a", "1"), e("b", "2"), e("c", "3")];
        // "c" nach ganz oben: kein Vorgänger.
        assert_eq!(plex_move_after(&entries, 2, 0).unwrap(), None);
        // "a" ans Ende: landet hinter "c".
        assert_eq!(plex_move_after(&entries, 0, 2).unwrap().as_deref(), Some("3"));
        // "a" eine Stelle nach unten: hinter "b".
        assert_eq!(plex_move_after(&entries, 0, 1).unwrap().as_deref(), Some("2"));
    }

    /// Spielt die Schritte so nach, wie Jellyfin rechnet (Position `to`), und
    /// prüft nach JEDEM Schritt, dass kein Eintrag fehlt oder doppelt ist.
    fn replay_jellyfin(entries: &[PlaylistEntry], steps: &[ReorderStep]) -> Vec<String> {
        let mut list: Vec<String> = entries.iter().map(|e| e.entry_id.clone()).collect();
        let mut all = list.clone();
        all.sort();
        for s in steps {
            let from = list.iter().position(|x| *x == s.entry_id).unwrap();
            let item = list.remove(from);
            list.insert(s.to as usize, item);
            let mut now = list.clone();
            now.sort();
            assert_eq!(now, all, "Abbruch nach diesem Schritt hätte Einträge verloren");
        }
        list
    }

    /// Dasselbe mit Plex-Zählung ("hinter Eintrag Y").
    fn replay_plex(entries: &[PlaylistEntry], steps: &[ReorderStep]) -> Vec<String> {
        let mut list: Vec<String> = entries.iter().map(|e| e.entry_id.clone()).collect();
        for s in steps {
            let from = list.iter().position(|x| *x == s.entry_id).unwrap();
            let item = list.remove(from);
            let to = match &s.after {
                None => 0,
                Some(a) => list.iter().position(|x| x == a).unwrap() + 1,
            };
            list.insert(to, item);
        }
        list
    }

    fn tracks_of(entries: &[PlaylistEntry], order: &[String]) -> Vec<String> {
        order.iter().map(|id| entries.iter().find(|e| &e.entry_id == id).unwrap().track_id.clone()).collect()
    }

    #[test]
    fn reorder_reaches_target_with_few_moves() {
        let entries = [e("a", "1"), e("b", "2"), e("c", "3"), e("d", "4")];
        // Ein Titel von oben nach unten: genau EIN Aufruf, nicht drei.
        let target = ids(&["b", "c", "d", "a"]);
        let steps = reorder_steps(&entries, &target).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0], ReorderStep { entry_id: "1".into(), to: 3, after: Some("4".into()) });
        assert_eq!(tracks_of(&entries, &replay_jellyfin(&entries, &steps)), target);
        assert_eq!(tracks_of(&entries, &replay_plex(&entries, &steps)), target);

        // Schon richtig: kein einziger Aufruf.
        assert!(reorder_steps(&entries, &ids(&["a", "b", "c", "d"])).unwrap().is_empty());

        // Umgedreht und gemischt, auch mit doppelten Titeln.
        let dup = [e("a", "1"), e("b", "2"), e("a", "3"), e("c", "4"), e("b", "5")];
        for target in [
            ids(&["b", "c", "a", "b", "a"]),
            ids(&["b", "a", "c", "a", "b"]),
            ids(&["a", "a", "b", "b", "c"]),
            ids(&["c", "b", "a", "b", "a"]),
        ] {
            let steps = reorder_steps(&dup, &target).unwrap();
            assert_eq!(tracks_of(&dup, &replay_jellyfin(&dup, &steps)), target);
            assert_eq!(tracks_of(&dup, &replay_plex(&dup, &steps)), target);
        }
    }

    #[test]
    fn reorder_refuses_ambiguous_entry_ids() {
        // Fehlt die Eintrags-ID, steht ersatzweise die Titel-ID darin; bei
        // doppelten Titeln wäre dann nicht klar, welcher gemeint ist.
        let entries = [e("a", "a"), e("b", "2"), e("a", "a")];
        assert!(reorder_steps(&entries, &ids(&["b", "a", "a"])).is_err());
    }

    #[test]
    fn sync_plan_adds_first_and_removes_only_what_is_gone() {
        let entries = [e("a", "1"), e("b", "2"), e("a", "3"), e("c", "4")];
        // Gleicher Inhalt, andere Folge: nichts anhängen, nichts löschen.
        assert_eq!(sync_plan(&entries, &ids(&["c", "a", "b", "a"])), SyncPlan::default());
        // "a" einmal weniger, "c" raus, "d" neu.
        let plan = sync_plan(&entries, &ids(&["d", "a", "b"]));
        assert_eq!(plan.add, ids(&["d"]));
        assert_eq!(plan.remove, ids(&["3", "4"]));

        // Danach (Server hat "d" als Eintrag 5 angehängt, 3 und 4 gelöscht)
        // stimmt die Folge nach dem Umsortieren.
        let after = [e("a", "1"), e("b", "2"), e("d", "5")];
        let target = ids(&["d", "a", "b"]);
        let steps = reorder_steps(&after, &target).unwrap();
        assert_eq!(tracks_of(&after, &replay_jellyfin(&after, &steps)), target);
    }
}
