import 'package:flutter/material.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/edit_l10n.dart';
import '../../l10n/library_l10n.dart';
import '../../src/rust/api/library.dart' as rust;
import '../../src/rust/api/models.dart';
import '../../src/rust/api/organize.dart' as organize;
import '../actions.dart';
import '../playlist_tools.dart';
import '../screens/playlist_screen.dart';
import 'album_widgets.dart' show kCollectionRowHeight;
import 'context_menu.dart';
import 'cover.dart';
import 'swipe_row.dart';

/// Zeilen für Playlists und Playlist-Ordner in der Bibliothek.
///
/// [PlaylistRow] hat dieselben Wischgesten wie Album-Zeilen („Sammlungen“
/// in den Einstellungen), ein Drei-Punkte-Menü und eine Stecknadel, wenn
/// die Playlist angepinnt ist. Die Titel werden erst beim Wischen geladen –
/// eine Liste mit 50 Playlists soll nicht 50 Anfragen auslösen.

/// Öffnet eine Playlist. Gibt `true` zurück, wenn sie sich dabei geändert
/// haben könnte (die Liste dahinter lädt dann neu).
Future<void> openPlaylist(BuildContext context, Playlist p, {VoidCallback? onChanged}) async {
  await Navigator.of(context).push(MaterialPageRoute(builder: (_) => PlaylistScreen(playlist: p)));
  // Titelzahl, Name oder Existenz können sich geändert haben.
  onChanged?.call();
}

class PlaylistRow extends StatelessWidget {
  const PlaylistRow({super.key, required this.playlist, this.onChanged});

  final Playlist playlist;

  /// Nach Umbenennen, Löschen, Ordnerwechsel, Anpinnen oder Zurückkehren.
  final VoidCallback? onChanged;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final app = AppState.instance;
    final theme = Theme.of(context);
    final p = playlist;
    void openMenu() => showPlaylistMenu(context, p, onChanged: onChanged);

    return ValueListenableBuilder(
      valueListenable: app.settings,
      builder: (context, settings, _) => SwipeRow(
        actions: settings.swipes.collectionRows,
        onAction: (a) async {
          await runSwipeAction(
            context,
            a,
            tracks: () async => (await rust.playlistDetail(id: p.id)).tracks,
            pin: (kind: organize.PinKind.playlist, id: p.id, name: p.name, coverArtId: p.coverArtId),
          );
        },
        child: InkWell(
          onTap: () => openPlaylist(context, p, onChanged: onChanged),
          onLongPress: openMenu,
          child: SizedBox(
            height: kCollectionRowHeight,
            child: Padding(
              padding: const EdgeInsets.only(left: 16),
              child: Row(
                children: [
                  Cover(coverId: p.coverArtId, size: 48),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(p.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: theme.textTheme.bodyLarge),
                        const SizedBox(height: 2),
                        ListenableBuilder(
                          listenable: app.pins,
                          builder: (context, _) => Row(
                            children: [
                              if (app.pins.isPinned(organize.PinKind.playlist, p.id))
                                Padding(
                                  padding: const EdgeInsets.only(right: 4),
                                  child: Icon(Icons.push_pin, size: 13, color: theme.colorScheme.primary),
                                ),
                              if (p.readOnly)
                                Padding(
                                  padding: const EdgeInsets.only(right: 4),
                                  child: Icon(Icons.lock_outline, size: 13, color: theme.hintColor),
                                ),
                              Expanded(
                                child: Text(
                                  [
                                    l.libSongCount(p.songCount ?? 0),
                                    // Fremde Playlists: wem sie gehört.
                                    if (p.readOnly && p.owner != null) p.owner!,
                                  ].join(' · '),
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: theme.textTheme.bodyMedium?.copyWith(color: theme.hintColor),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                  MoreButton(onPressed: openMenu),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Zeile für einen Playlist-Ordner (nur lokal, siehe `organize.rs`).
class FolderRow extends StatelessWidget {
  const FolderRow({super.key, required this.folder, required this.onTap, required this.onChanged});

  final organize.PlaylistFolder folder;
  final VoidCallback onTap;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final theme = Theme.of(context);
    void openMenu() => showFolderMenu(context, folder, onChanged: onChanged);
    return InkWell(
      onTap: onTap,
      onLongPress: openMenu,
      child: SizedBox(
        height: kCollectionRowHeight,
        child: Padding(
          padding: const EdgeInsets.only(left: 16),
          child: Row(
            children: [
              Container(
                width: 48,
                height: 48,
                decoration: BoxDecoration(
                  color: theme.colorScheme.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(6),
                ),
                child: Icon(Icons.folder_outlined, color: theme.colorScheme.primary),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(folder.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: theme.textTheme.bodyLarge),
                    const SizedBox(height: 2),
                    Text(
                      l.playlistCount(folder.playlistIds.length),
                      maxLines: 1,
                      style: theme.textTheme.bodyMedium?.copyWith(color: theme.hintColor),
                    ),
                  ],
                ),
              ),
              MoreButton(onPressed: openMenu),
            ],
          ),
        ),
      ),
    );
  }
}

/// Menü eines Ordners: umbenennen, löschen (Playlists bleiben).
Future<void> showFolderMenu(
  BuildContext context,
  organize.PlaylistFolder folder, {
  required VoidCallback onChanged,
}) {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  void toast(String text) => messenger
    ..hideCurrentSnackBar()
    ..showSnackBar(SnackBar(content: Text(text), behavior: SnackBarBehavior.floating));
  return showSimpleMenu(
    context,
    title: folder.name,
    subtitle: l.playlistCount(folder.playlistIds.length),
    entries: [
      TrackMenuExtra(
        icon: Icons.edit_outlined,
        label: l.renameFolder,
        onTap: () async {
          final name = await askName(
            context,
            title: l.renameFolder,
            hint: l.folderName,
            confirm: l.renameFolder,
            initial: folder.name,
          );
          if (name == null || name.isEmpty) return;
          try {
            await organize.renamePlaylistFolder(id: folder.id, name: name);
            onChanged();
          } catch (e) {
            toast('$e');
          }
        },
      ),
      TrackMenuExtra(
        icon: Icons.folder_delete_outlined,
        label: l.deleteFolder,
        onTap: () async {
          final ok = await confirm(
            context,
            title: l.deleteFolder,
            text: l.deleteFolderQuestion(folder.name),
            confirmLabel: l.delete,
          );
          if (!ok) return;
          try {
            await organize.deletePlaylistFolder(id: folder.id);
            onChanged();
          } catch (e) {
            toast('$e');
          }
        },
      ),
    ],
  );
}

/// Ordner anlegen (Dialog). Gibt `true` zurück, wenn einer angelegt wurde.
Future<bool> createFolderFlow(BuildContext context) async {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  final name = await askName(context, title: l.newFolder, hint: l.folderName, confirm: l.create);
  if (name == null || name.isEmpty) return false;
  try {
    await organize.createPlaylistFolder(name: name);
    return true;
  } catch (e) {
    messenger.showSnackBar(SnackBar(content: Text('$e'), behavior: SnackBarBehavior.floating));
    return false;
  }
}

/// Inhalt eines Ordners: die Playlists darin, in ihrer Reihenfolge.
class FolderScreen extends StatefulWidget {
  const FolderScreen({super.key, required this.folderId, required this.playlists});

  final String folderId;

  /// Alle Playlists des Servers (die Seite sucht sich die passenden heraus).
  final List<Playlist> playlists;

  @override
  State<FolderScreen> createState() => _FolderScreenState();
}

class _FolderScreenState extends State<FolderScreen> {
  organize.PlaylistFolder? _folder;
  late List<Playlist> _all = widget.playlists;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final folders = await organize.listPlaylistFolders();
      // Playlists frisch holen (Name/Anzahl könnten sich geändert haben).
      final all = AppState.instance.offline.value ? _all : await rust.playlists();
      if (!mounted) return;
      setState(() {
        _all = all;
        _folder = folders.where((f) => f.id == widget.folderId).firstOrNull;
      });
      // Ordner gelöscht (z. B. über das Menü oben): Seite schließen.
      if (_folder == null && mounted) Navigator.of(context).pop();
    } catch (e) {
      if (mounted) showToast(context, '$e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final folder = _folder;
    final byId = {for (final p in _all) p.id: p};
    final items = [
      for (final id in folder?.playlistIds ?? const <String>[])
        if (byId[id] != null) byId[id]!,
    ];
    return Scaffold(
      appBar: AppBar(
        title: Text(folder?.name ?? ''),
        actions: [
          if (folder != null)
            MoreButton(onPressed: () => showFolderMenu(context, folder, onChanged: _load)),
        ],
      ),
      body: folder == null
          ? const Center(child: CircularProgressIndicator())
          : items.isEmpty
          ? Center(
              child: Padding(
                padding: const EdgeInsets.all(24),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const Icon(Icons.folder_open_outlined, size: 48),
                    const SizedBox(height: 12),
                    Text(l.emptyFolder, style: Theme.of(context).textTheme.titleMedium),
                    const SizedBox(height: 4),
                    Text(l.emptyFolderDetail, textAlign: TextAlign.center),
                  ],
                ),
              ),
            )
          : ListView.builder(
              itemExtent: kCollectionRowHeight,
              itemCount: items.length,
              itemBuilder: (_, i) => PlaylistRow(key: ValueKey(items[i].id), playlist: items[i], onChanged: _load),
            ),
    );
  }
}
