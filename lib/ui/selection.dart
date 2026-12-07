import 'package:flutter/material.dart';

import '../app_state.dart';
import '../l10n.dart';
import '../l10n/edit_l10n.dart';
import '../src/rust/api/models.dart';
import '../src/rust/api/settings.dart' show SwipeAction;
import 'actions.dart';
import 'widgets/context_menu.dart' show TrackMenuExtra;

/// Auswahlmodus für Titellisten (Roadmap-Punkt 12): mehrere Titel ankreuzen
/// und gemeinsam zur Warteschlange, in eine Playlist, herunterladen,
/// Download entfernen, als Favorit markieren – in eigenen Playlists auch
/// entfernen oder gesammelt verschieben.
///
/// Aufbau:
///  - [TrackSelection] merkt sich, WAS ausgewählt ist (reine Logik, getestet).
///  - [selectionAppBar] ersetzt die Kopfzeile, solange ausgewählt wird.
///  - [SelectionActionBar] zeigt unten die Aktionen.
///
/// WARUM Positionen statt Titel-IDs? In Playlists darf derselbe Titel
/// mehrfach vorkommen. „Den zweiten von zwei gleichen“ entfernen geht nur
/// über die Position.

/// Was in einer Liste ausgewählt ist.
class TrackSelection extends ChangeNotifier {
  bool _active = false;
  final Set<int> _selected = {};

  /// `true` = Auswahlmodus an (auch wenn noch nichts angekreuzt ist).
  bool get active => _active;
  int get count => _selected.length;
  bool isSelected(int index) => _selected.contains(index);

  /// Positionen aufsteigend (für stabile Reihenfolge beim Handeln).
  List<int> get indices => _selected.toList()..sort();

  /// Auswahlmodus starten, optional gleich mit einem angekreuzten Eintrag.
  void start([int? first]) {
    _active = true;
    _selected.clear();
    if (first != null) _selected.add(first);
    notifyListeners();
  }

  void stop() {
    if (!_active && _selected.isEmpty) return;
    _active = false;
    _selected.clear();
    notifyListeners();
  }

  void toggle(int index) {
    if (!_selected.remove(index)) _selected.add(index);
    notifyListeners();
  }

  bool allSelected(int total) => total > 0 && _selected.length >= total;

  /// „Alle auswählen“ – oder, wenn schon alle gewählt sind, alle abwählen.
  void toggleAll(int total) {
    if (allSelected(total)) {
      _selected.clear();
    } else {
      _selected
        ..clear()
        ..addAll(List.generate(total, (i) => i));
    }
    notifyListeners();
  }

  /// Die ausgewählten Einträge aus [items], in Listenreihenfolge. Positionen
  /// außerhalb der Liste (Liste hat sich geändert) werden übergangen.
  List<T> pick<T>(List<T> items) => [
    for (final i in indices)
      if (i >= 0 && i < items.length) items[i],
  ];
}

// ---------------------------------------------------------------------------
// Reine Listen-Helfer (auch von der Playlist-Seite benutzt, getestet)
// ---------------------------------------------------------------------------

/// `ReorderableList` meldet das Ziel VOR dem Herausnehmen. Für „herausnehmen
/// und einfügen“ (wie in Rust `apply_move`) muss es nach unten um eins
/// korrigiert werden.
int reorderTarget(int oldIndex, int newIndex) => newIndex > oldIndex ? newIndex - 1 : newIndex;

/// Verschiebt einen Eintrag (herausnehmen, an [to] einfügen).
List<T> moveItem<T>(List<T> items, int from, int to) {
  final out = [...items];
  final item = out.removeAt(from);
  out.insert(to.clamp(0, out.length), item);
  return out;
}

/// Entfernt die Einträge an [indices].
List<T> removeIndices<T>(List<T> items, Iterable<int> indices) {
  final drop = indices.toSet();
  return [
    for (var i = 0; i < items.length; i++)
      if (!drop.contains(i)) items[i],
  ];
}

/// Setzt die Einträge an [removed] (Positionen der ALTEN Liste) wieder ein –
/// für „Rückgängig“ nach dem Entfernen.
List<T> restoreIndices<T>(List<T> current, Map<int, T> removed) {
  final out = [...current];
  for (final i in removed.keys.toList()..sort()) {
    out.insert(i.clamp(0, out.length), removed[i] as T);
  }
  return out;
}

/// Gesammelt verschieben: die gewählten Einträge (in ihrer Reihenfolge)
/// ganz nach oben oder ganz nach unten. Gleiche Regel wie Rust
/// `apply_move_block`.
List<T> moveBlock<T>(List<T> items, Iterable<int> indices, {required bool toTop}) {
  final chosen = indices.toSet();
  final block = [
    for (var i = 0; i < items.length; i++)
      if (chosen.contains(i)) items[i],
  ];
  final rest = [
    for (var i = 0; i < items.length; i++)
      if (!chosen.contains(i)) items[i],
  ];
  return toTop ? [...block, ...rest] : [...rest, ...block];
}

// ---------------------------------------------------------------------------
// Oberfläche
// ---------------------------------------------------------------------------

/// Kopfzeile im Auswahlmodus: × (beenden), Anzahl, „Alle auswählen“.
PreferredSizeWidget selectionAppBar(
  BuildContext context,
  TrackSelection selection,
  int total,
) {
  final l = L.of(context);
  final all = selection.allSelected(total);
  return AppBar(
    leading: IconButton(
      tooltip: l.endSelection,
      icon: const Icon(Icons.close),
      onPressed: selection.stop,
    ),
    title: Text(l.selectedCount(selection.count)),
    actions: [
      IconButton(
        tooltip: all ? l.selectNone : l.selectAll,
        icon: Icon(all ? Icons.deselect : Icons.select_all),
        onPressed: () => selection.toggleAll(total),
      ),
    ],
  );
}

/// Untere Leiste mit den Aktionen für die Auswahl.
///
/// [tracks] liefert die ausgewählten Titel (in Listenreihenfolge).
/// [extras] sind seitenabhängige Aktionen (in eigenen Playlists: Entfernen,
/// nach oben/unten); sie bekommen selbst die Auswahl und beenden sie.
class SelectionActionBar extends StatelessWidget {
  const SelectionActionBar({
    super.key,
    required this.selection,
    required this.tracks,
    this.extras = const [],
  });

  final TrackSelection selection;
  final List<Track> Function() tracks;
  final List<TrackMenuExtra> extras;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final app = AppState.instance;
    final theme = Theme.of(context);
    final picked = tracks();
    final enabled = picked.isNotEmpty;
    final anyDownloaded = picked.any((t) => app.downloads.isKnown(t.id));
    final allStarred = enabled && picked.every(app.favorites.isTrackStarred);

    Widget button(IconData icon, String label, VoidCallback onPressed) => IconButton(
      tooltip: label,
      icon: Icon(icon),
      onPressed: enabled ? onPressed : null,
    );

    return Material(
      color: theme.colorScheme.surfaceContainer,
      child: SafeArea(
        top: false,
        child: SizedBox(
          height: 56,
          child: SingleChildScrollView(
            // Bei großer Schrift oder schmalem Gerät lieber waagrecht
            // scrollen als Knöpfe abschneiden.
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                button(Icons.queue_music, l.swipeActionName(SwipeAction.addToQueue), () async {
                  final list = tracks();
                  selection.stop();
                  await app.player.addToQueue(list);
                  if (context.mounted) showToast(context, l.tracksAddedToQueue(list.length));
                }),
                button(Icons.playlist_add, l.addToPlaylistTitle, () async {
                  final list = tracks();
                  await showAddToPlaylistSheet(context, list);
                  selection.stop();
                }),
                button(Icons.download_outlined, l.swipeActionName(SwipeAction.download), () async {
                  final list = tracks();
                  selection.stop();
                  final n = await app.downloads.download(list, app.settings.value);
                  if (!context.mounted) return;
                  showToast(context, switch (n) {
                    -1 => l.downloadLimitReached,
                    0 => l.alreadyDownloaded,
                    _ => l.downloadStarted,
                  });
                }),
                if (anyDownloaded)
                  button(Icons.delete_outline, l.removeDownload, () async {
                    final list = [for (final t in tracks()) if (app.downloads.isKnown(t.id)) t];
                    selection.stop();
                    for (final t in list) {
                      await app.downloads.remove(t.id);
                    }
                    if (context.mounted) showToast(context, l.downloadsRemoved(list.length));
                  }),
                button(
                  allStarred ? Icons.favorite : Icons.favorite_border,
                  allStarred ? l.removeFavorite : l.addFavorite,
                  () => _setFavorites(context, tracks(), !allStarred),
                ),
                for (final e in extras) button(e.icon, e.label, e.onTap),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// Alle ausgewählten Titel auf denselben Favoriten-Stand bringen. Titel,
  /// die schon so sind, werden übersprungen (keine unnötigen Anfragen).
  Future<void> _setFavorites(BuildContext context, List<Track> list, bool starred) async {
    final l = L.of(context);
    final app = AppState.instance;
    final messenger = ScaffoldMessenger.of(context);
    selection.stop();
    var queued = false;
    try {
      for (final t in list) {
        if (app.favorites.isTrackStarred(t) == starred) continue;
        await app.favorites.set(StarKind.track, t.id, starred);
        queued |= app.favorites.lastQueued;
      }
      final text = starred ? l.favoritesAdded(list.length) : l.removedFromFavorites;
      messenger
        ..hideCurrentSnackBar()
        ..showSnackBar(
          SnackBar(
            content: Text(queued ? '$text · ${l.queuedForLater}' : text),
            behavior: SnackBarBehavior.floating,
          ),
        );
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text('$e'), behavior: SnackBarBehavior.floating));
    }
  }
}
