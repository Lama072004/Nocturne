import 'package:flutter/material.dart';

import '../../app_state.dart';
import '../../downloads/auto_sync.dart';
import '../../l10n.dart';
import '../../l10n/detail_l10n.dart';
import '../../l10n/edit_l10n.dart';
import '../../l10n/player_l10n.dart';
import '../../src/rust/api/edits.dart' as edits;
import '../../src/rust/api/library.dart' as rust;
import '../../src/rust/api/models.dart';
import '../../src/rust/api/organize.dart' as organize;
import '../../src/rust/api/settings.dart' show SwipeAction;
import '../../src/rust/api/smart.dart' as smart;
import '../actions.dart';
import '../playlist_tools.dart';
import '../selection.dart';
import '../widgets/async_view.dart';
import '../widgets/context_menu.dart';
import '../widgets/track_tile.dart';
import 'track_list_screen.dart';

/// Seite einer Server-Playlist mit Bearbeiten (Roadmap-Punkt 1).
///
/// Was hier geht (eigene Playlist, online):
///  - Titel entfernen (Menü, Bearbeiten-Ansicht, Auswahl) – mit „Rückgängig“
///  - per Ziehen umsortieren (Bearbeiten-Ansicht)
///  - ausgewählte Titel gesammelt nach oben/unten verschieben
///  - umbenennen, löschen (mit Rückfrage), in Ordner legen, anpinnen
///
/// Fremde oder vom Server erzeugte Playlists zeigen einen Hinweis statt der
/// Bearbeiten-Knöpfe; offline ist Bearbeiten gesperrt (ebenfalls mit Hinweis).
///
/// # Wie Änderungen zum Server gehen
/// Die Anzeige ändert sich sofort. Die Anfragen laufen danach der Reihe nach
/// (eine Kette von Futures), jede mit der Titelliste, die der Server zu
/// diesem Zeitpunkt haben MUSS. Weicht er ab (anderes Gerät hat geändert),
/// lehnt Rust ab, die Seite lädt neu und sagt es. So trifft „entferne Titel
/// an Position 5“ nie einen falschen Titel.
///
/// Beim Entfernen wartet die App mit dem Senden, bis der „Rückgängig“-
/// Hinweis verschwunden ist. WARUM? Ein Rückgängig nach dem Senden müsste
/// den Titel am Server wieder EINFÜGEN – an der alten Position geht das bei
/// Subsonic gar nicht. Erst warten, dann senden, ist einfacher und sicherer.
class PlaylistScreen extends StatefulWidget {
  const PlaylistScreen({super.key, required this.playlist});

  /// Stand aus der Liste; Name/Schreibschutz werden beim Laden aufgefrischt.
  final Playlist playlist;

  @override
  State<PlaylistScreen> createState() => _PlaylistScreenState();
}

/// Ein Entfernen, das noch auf das Ende des „Rückgängig“-Hinweises wartet.
class _PendingRemoval {
  _PendingRemoval(this.before, this.indices);

  /// Liste vor dem Entfernen (= Stand am Server).
  final List<Track> before;
  final List<int> indices;
}

class _PlaylistScreenState extends State<PlaylistScreen> {
  final _app = AppState.instance;
  final _selection = TrackSelection();

  late Playlist _playlist = widget.playlist;

  /// Was die Seite zeigt.
  List<Track>? _tracks;

  /// Was der Server (nach allen schon abgeschickten Änderungen) haben muss.
  List<Track> _server = const [];
  Object? _error;
  bool _keepOffline = false;
  bool _editing = false;

  _PendingRemoval? _pending;
  ScaffoldFeatureController<SnackBar, SnackBarClosedReason>? _undoSnack;

  /// Reihenfolge der Server-Anfragen.
  Future<void> _chain = Future.value();

  /// Wird bei jedem Neuladen erhöht. Anfragen aus einer älteren „Generation“
  /// werden übersprungen (ihre Annahmen über die Liste stimmen nicht mehr).
  int _generation = 0;

  /// Wurde in dieser Sitzung etwas geändert? Dann beim Verlassen die
  /// „offline aktuell halten“-Downloads abgleichen.
  bool _changed = false;

  @override
  void initState() {
    super.initState();
    _selection.addListener(_onSelection);
    _app.offline.addListener(_onOffline);
    _reload();
    smart
        .pinnedPlaylists()
        .then((list) {
          if (mounted) setState(() => _keepOffline = list.any((p) => p.id == _playlist.id));
        })
        .catchError((_) {});
  }

  late ScaffoldMessengerState _messenger;
  late L _l;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _messenger = ScaffoldMessenger.of(context);
    _l = L.of(context);
  }

  @override
  void dispose() {
    // Ein noch wartendes Entfernen jetzt senden: Wer die Seite verlässt,
    // hat sich gegen „Rückgängig“ entschieden. Der Hinweis wird geschlossen,
    // damit niemand auf ein „Rückgängig“ ohne Wirkung tippt.
    _commitPendingRemoval();
    _undoSnack?.close();
    _selection
      ..removeListener(_onSelection)
      ..dispose();
    _app.offline.removeListener(_onOffline);
    if (_changed) {
      // Erst nach den letzten Anfragen abgleichen, sonst lädt Auto-Sync
      // womöglich noch den alten Stand.
      _chain.whenComplete(AutoSync.run);
    }
    super.dispose();
  }

  void _onSelection() => setState(() {});

  void _onOffline() {
    if (!mounted) return;
    // Offline: Bearbeiten beenden (die Knöpfe sind dann gesperrt).
    setState(() {
      if (_app.offline.value) _editing = false;
    });
  }

  bool get _canEdit => canEditPlaylist(_playlist);

  Future<void> _reload() async {
    _generation++;
    try {
      final detail = await rust.playlistDetail(id: _playlist.id);
      if (!mounted) return;
      setState(() {
        _playlist = detail.playlist;
        _tracks = detail.tracks;
        _server = detail.tracks;
        _error = null;
        _pending = null;
      });
      _selection.stop();
    } catch (e) {
      if (!mounted) return;
      setState(() => _error = e);
    }
  }

  // -----------------------------------------------------------------------
  // Server-Anfragen der Reihe nach
  // -----------------------------------------------------------------------

  /// Hängt eine Anfrage an die Kette. Scheitert sie, wird neu geladen.
  void _enqueue(Future<void> Function() op) {
    final generation = _generation;
    // Aus dem Zwischenspeicher, nicht aus `context`: `_enqueue` läuft auch
    // aus `dispose` heraus, und dort darf der Baum nicht mehr befragt werden.
    final messenger = _messenger;
    final l = _l;
    _changed = true;
    _chain = _chain.then((_) async {
      if (generation != _generation) return;
      try {
        await op();
      } catch (e) {
        if (generation != _generation) return;
        _generation++;
        final text = '$e'.contains('geändert') ? l.playlistChangedElsewhere : '$e';
        messenger.showSnackBar(SnackBar(content: Text(text), behavior: SnackBarBehavior.floating));
        if (mounted) await _reload();
      }
    });
  }

  List<String> _ids(List<Track> list) => [for (final t in list) t.id];

  /// Erklärt, warum gerade nicht bearbeitet werden kann.
  bool _guardEdit() {
    if (_canEdit) return true;
    final l = L.of(context);
    showToast(context, _app.offline.value ? l.offlineEditLocked : l.readOnlyPlaylist);
    return false;
  }

  // -----------------------------------------------------------------------
  // Entfernen mit Rückgängig
  // -----------------------------------------------------------------------

  void _remove(List<int> indices) {
    final tracks = _tracks;
    if (tracks == null || indices.isEmpty || !_guardEdit()) return;
    // Erst ein noch wartendes Entfernen abschicken: Es gibt immer nur
    // EIN offenes „Rückgängig“, sonst stimmen die Positionen nicht mehr.
    _commitPendingRemoval();
    final l = L.of(context);
    final pending = _PendingRemoval(tracks, [...indices]..sort());
    setState(() {
      _pending = pending;
      _tracks = removeIndices(tracks, indices);
    });
    _selection.stop();
    final messenger = ScaffoldMessenger.of(context)..hideCurrentSnackBar();
    final snack = messenger.showSnackBar(
      SnackBar(
        content: Text(l.removedFromPlaylist(indices.length)),
        duration: const Duration(seconds: 4),
        behavior: SnackBarBehavior.floating,
        action: SnackBarAction(label: l.undo, onPressed: () => _undo(pending)),
      ),
    );
    _undoSnack = snack;
    // Verschwindet der Hinweis ohne „Rückgängig“: jetzt senden.
    snack.closed.then((_) => _commitPendingRemoval(pending));
  }

  void _undo(_PendingRemoval pending) {
    if (_pending != pending) return;
    _pending = null;
    if (mounted) setState(() => _tracks = pending.before);
  }

  /// Schickt das wartende Entfernen ab. Mit [only] nur, wenn es genau dieses
  /// ist (der Hinweis eines älteren Entfernens soll kein neueres auslösen).
  void _commitPendingRemoval([_PendingRemoval? only]) {
    final pending = _pending;
    if (pending == null || (only != null && pending != only)) return;
    _pending = null;
    final id = _playlist.id;
    final expected = _ids(pending.before);
    _server = removeIndices(pending.before, pending.indices);
    _enqueue(() => edits.removeFromPlaylist(playlistId: id, indices: pending.indices, expected: expected));
  }

  // -----------------------------------------------------------------------
  // Verschieben
  // -----------------------------------------------------------------------

  void _move(int from, int to) {
    final tracks = _tracks;
    if (tracks == null || from == to || !_guardEdit()) return;
    _commitPendingRemoval();
    final expected = _ids(_server);
    final next = moveItem(tracks, from, to);
    setState(() => _tracks = next);
    _server = next;
    final id = _playlist.id;
    _enqueue(() => edits.moveInPlaylist(playlistId: id, from: from, to: to, expected: expected));
  }

  void _moveSelected({required bool toTop}) {
    final tracks = _tracks;
    if (tracks == null || !_guardEdit()) return;
    _commitPendingRemoval();
    final indices = _selection.indices;
    final expected = _ids(_server);
    final next = moveBlock(_tracks!, indices, toTop: toTop);
    setState(() => _tracks = next);
    _selection.stop();
    _server = next;
    final id = _playlist.id;
    _enqueue(() => edits.setPlaylistTracks(playlistId: id, songIds: _ids(next), expected: expected));
  }

  // -----------------------------------------------------------------------
  // Playlist als Ganzes
  // -----------------------------------------------------------------------

  Future<void> _toggleKeepOffline() async {
    final l = L.of(context);
    final next = !_keepOffline;
    await smart.setPlaylistPinned(id: _playlist.id, name: _playlist.name, pinned: next);
    if (!mounted) return;
    setState(() => _keepOffline = next);
    if (next) {
      showToast(context, l.keepOfflineOn);
      AutoSync.run();
    }
  }

  Future<void> _rename() async {
    if (!_guardEdit()) return;
    final name = await renamePlaylistFlow(context, _playlist);
    if (name == null || !mounted) return;
    setState(() => _playlist = _renamed(_playlist, name));
  }

  Future<void> _delete() async {
    if (!_guardEdit()) return;
    // Erst alle offenen Änderungen abschließen, dann löschen.
    _commitPendingRemoval();
    await _chain;
    if (!mounted) return;
    if (await deletePlaylistFlow(context, _playlist) && mounted) {
      Navigator.of(context).pop(true);
    }
  }

  Future<void> _togglePin() async {
    final p = _playlist;
    await runSwipeAction(
      context,
      SwipeAction.togglePin,
      tracks: () async => _tracks ?? const [],
      pin: (kind: organize.PinKind.playlist, id: p.id, name: p.name, coverArtId: p.coverArtId),
    );
    if (mounted) setState(() {});
  }

  void _startSelection([int? first]) {
    _commitPendingRemoval();
    setState(() => _editing = false);
    _selection.start(first);
  }

  // -----------------------------------------------------------------------
  // Bauen
  // -----------------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final tracks = _tracks;
    final selecting = _selection.active;

    return PopScope(
      // Zurück-Taste beendet erst die Auswahl bzw. das Bearbeiten.
      canPop: !selecting && !_editing,
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) return;
        if (selecting) {
          _selection.stop();
        } else {
          setState(() => _editing = false);
        }
      },
      child: Scaffold(
        appBar: selecting ? selectionAppBar(context, _selection, tracks?.length ?? 0) : _appBar(l),
        body: _body(l, tracks),
        bottomNavigationBar: selecting && tracks != null
            ? SelectionActionBar(
                selection: _selection,
                tracks: () => _selection.pick(tracks),
                extras: [
                  if (_canEdit) ...[
                    TrackMenuExtra(
                      icon: Icons.playlist_remove,
                      label: l.removeFromPlaylist,
                      onTap: () => _remove(_selection.indices),
                    ),
                    TrackMenuExtra(
                      icon: Icons.vertical_align_top,
                      label: l.moveToTop,
                      onTap: () => _moveSelected(toTop: true),
                    ),
                    TrackMenuExtra(
                      icon: Icons.vertical_align_bottom,
                      label: l.moveToBottom,
                      onTap: () => _moveSelected(toTop: false),
                    ),
                  ],
                ],
              )
            : null,
      ),
    );
  }

  PreferredSizeWidget _appBar(L l) {
    final theme = Theme.of(context);
    final pinned = _app.pins.isPinned(organize.PinKind.playlist, _playlist.id);
    final editable = !_playlist.readOnly && edits.serverCapabilities().editPlaylists;
    return AppBar(
      title: Text(_playlist.name),
      actions: [
        IconButton(
          tooltip: l.keepOffline,
          icon: Icon(_keepOffline ? Icons.offline_pin : Icons.offline_pin_outlined),
          color: _keepOffline ? theme.colorScheme.primary : null,
          onPressed: _toggleKeepOffline,
        ),
        if (editable)
          IconButton(
            tooltip: _editing ? l.editDone : l.editPlaylist,
            icon: Icon(_editing ? Icons.check : Icons.edit_outlined),
            onPressed: () {
              if (!_editing && !_guardEdit()) return;
              _commitPendingRemoval();
              setState(() => _editing = !_editing);
            },
          ),
        PopupMenuButton<String>(
          tooltip: l.moreOptions,
          onSelected: (v) async {
            switch (v) {
              case 'select':
                _startSelection();
              case 'pin':
                await _togglePin();
              case 'folder':
                await showMoveToFolderSheet(context, [_playlist.id]);
              case 'rename':
                await _rename();
              case 'delete':
                await _delete();
            }
          },
          itemBuilder: (_) => [
            PopupMenuItem(value: 'select', child: Text(l.select)),
            PopupMenuItem(value: 'pin', child: Text(pinned ? l.unpin : l.pin)),
            PopupMenuItem(value: 'folder', child: Text(l.moveToFolder)),
            if (editable) ...[
              PopupMenuItem(value: 'rename', child: Text(l.renamePlaylist)),
              PopupMenuItem(value: 'delete', child: Text(l.deletePlaylist)),
            ],
          ],
        ),
      ],
    );
  }

  Widget _body(L l, List<Track>? tracks) {
    if (tracks == null) {
      if (_error != null) {
        return Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(padding: const EdgeInsets.all(24), child: Text('$_error', textAlign: TextAlign.center)),
              FilledButton(onPressed: _reload, child: Text(l.retry)),
            ],
          ),
        );
      }
      return const Center(child: CircularProgressIndicator());
    }
    final theme = Theme.of(context);
    final secs = tracks.fold<int>(0, (s, t) => s + (t.durationSecs ?? 0));

    // Hinweis, warum nicht bearbeitet werden kann (nur wenn es zutrifft).
    final String? lockHint = _playlist.readOnly
        ? l.readOnlyPlaylist
        : _app.offline.value
        ? l.offlineEditLocked
        : null;

    return RefreshIndicator(
      onRefresh: () async {
        _commitPendingRemoval();
        await _chain;
        await _reload();
      },
      child: CustomScrollView(
        physics: const AlwaysScrollableScrollPhysics(),
        slivers: [
          if (lockHint != null)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(16, 4, 16, 4),
                child: Row(
                  children: [
                    Icon(Icons.lock_outline, size: 18, color: theme.hintColor),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(lockHint, style: theme.textTheme.bodySmall?.copyWith(color: theme.hintColor)),
                    ),
                  ],
                ),
              ),
            ),
          SliverToBoxAdapter(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      [l.songs(tracks.length), if (secs > 0) l.totalLength(secs)].join(' · '),
                      style: theme.textTheme.bodyMedium?.copyWith(color: theme.hintColor),
                    ),
                  ),
                  if (!_editing) ...[
                    DetailDownloadButton(tracks: tracks),
                    DetailPlayButtons(tracks: tracks, name: _playlist.name),
                  ],
                ],
              ),
            ),
          ),
          if (tracks.isEmpty)
            SliverFillRemaining(
              hasScrollBody: false,
              child: EmptyHint(icon: Icons.music_off_outlined, text: l.empty),
            )
          else if (_editing)
            _editList(l, theme, tracks)
          else
            SliverFixedExtentList.builder(
              itemExtent: kTrackRowHeight,
              itemCount: tracks.length,
              itemBuilder: (context, i) => TrackTile(
                track: tracks[i],
                selected: _selection.active ? _selection.isSelected(i) : null,
                onSelectToggle: () => _selection.toggle(i),
                onTap: () => _app.player.playContext(tracks, i, name: _playlist.name),
                menuExtras: [
                  TrackMenuExtra(icon: Icons.checklist, label: l.select, onTap: () => _startSelection(i)),
                  if (_canEdit)
                    TrackMenuExtra(
                      icon: Icons.playlist_remove,
                      label: l.removeFromPlaylist,
                      onTap: () => _remove([i]),
                    ),
                ],
              ),
            ),
          const SliverToBoxAdapter(child: SizedBox(height: 96)),
        ],
      ),
    );
  }

  /// Bearbeiten-Ansicht: Griff zum Ziehen rechts, Entfernen-Knopf links.
  Widget _editList(L l, ThemeData theme, List<Track> tracks) => SliverReorderableList(
    itemCount: tracks.length,
    // Gleiche Hülle wie in der Warteschlange: Die gezogene Zeile schwebt in
    // einem Overlay ohne „Material“ – ohne Hülle wirft Flutter einen Fehler.
    proxyDecorator: (child, _, _) => Material(
      elevation: 6,
      color: theme.colorScheme.surfaceContainerHigh,
      child: child,
    ),
    onReorder: (from, to) => _move(from, reorderTarget(from, to)),
    itemBuilder: (context, i) {
      final t = tracks[i];
      return SizedBox(
        // Key aus Position + ID: Doppelte Titel in einer Playlist dürfen
        // nicht denselben Key haben.
        key: ValueKey('$i:${t.id}'),
        height: kTrackRowHeight,
        child: Row(
          children: [
            IconButton(
              tooltip: l.removeFromPlaylist,
              icon: Icon(Icons.remove_circle_outline, color: theme.colorScheme.error),
              onPressed: () => _remove([i]),
            ),
            Expanded(
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(t.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: theme.textTheme.bodyLarge),
                  Text(
                    t.artist ?? '',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.bodyMedium?.copyWith(color: theme.hintColor),
                  ),
                ],
              ),
            ),
            ReorderableDragStartListener(
              index: i,
              child: Tooltip(
                message: l.dragToReorder,
                child: const SizedBox(width: 56, height: 56, child: Icon(Icons.drag_handle)),
              ),
            ),
          ],
        ),
      );
    },
  );
}

/// Kopie mit neuem Namen (die erzeugten Klassen haben kein `copyWith`).
Playlist _renamed(Playlist p, String name) => Playlist(
  id: p.id,
  name: name,
  songCount: p.songCount,
  durationSecs: p.durationSecs,
  coverArtId: p.coverArtId,
  owner: p.owner,
  readOnly: p.readOnly,
);
