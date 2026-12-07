import 'package:flutter/material.dart';

import '../app_state.dart';
import '../l10n.dart';
import '../l10n/edit_l10n.dart';
import '../src/rust/api/edits.dart' as edits;
import '../src/rust/api/library.dart' as rust;
import '../src/rust/api/models.dart';
import '../src/rust/api/organize.dart' as organize;
import '../src/rust/api/settings.dart' show SwipeAction;
import 'actions.dart';
import 'widgets/context_menu.dart';

/// Gemeinsame Werkzeuge rund um Playlists: Namensdialog, Rückfrage,
/// Umbenennen, Löschen, „In Ordner verschieben“ und das Playlist-Menü.
///
/// WARUM eine eigene Datei? Dieselben Abläufe gibt es in der Bibliothek
/// (Menü einer Playlist-Zeile) und auf der Playlist-Seite. Liegen sie an
/// einer Stelle, fragen beide gleich nach und räumen gleich auf.

/// Darf die App diese Playlist gerade bearbeiten? Gründe dagegen: fremde
/// oder vom Server erzeugte Playlist, Server kann es nicht, oder offline.
bool canEditPlaylist(Playlist p) =>
    !p.readOnly && edits.serverCapabilities().editPlaylists && !AppState.instance.offline.value;

/// Fragt einen Namen ab. `null` = abgebrochen, sonst der getrimmte Text.
Future<String?> askName(
  BuildContext context, {
  required String title,
  required String hint,
  required String confirm,
  String initial = '',
}) => showDialog<String>(
  context: context,
  builder: (_) => _NameDialog(title: title, hint: hint, confirm: confirm, initial: initial),
);

/// Ja/Nein-Rückfrage. [destructive] färbt den Bestätigen-Knopf rot.
Future<bool> confirm(
  BuildContext context, {
  required String title,
  required String text,
  required String confirmLabel,
  bool destructive = false,
}) async {
  final l = L.of(context);
  final ok = await showDialog<bool>(
    context: context,
    builder: (context) {
      final scheme = Theme.of(context).colorScheme;
      return AlertDialog(
        title: Text(title),
        content: Text(text),
        actions: [
          TextButton(onPressed: () => Navigator.of(context).pop(false), child: Text(l.cancel)),
          FilledButton(
            style: destructive
                ? FilledButton.styleFrom(backgroundColor: scheme.error, foregroundColor: scheme.onError)
                : null,
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(confirmLabel),
          ),
        ],
      );
    },
  );
  return ok ?? false;
}

/// Umbenennen mit Dialog. Gibt den neuen Namen zurück oder `null`.
Future<String?> renamePlaylistFlow(BuildContext context, Playlist p) async {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  final name = await askName(
    context,
    title: l.renamePlaylist,
    hint: l.playlistName,
    confirm: l.renamePlaylist,
    initial: p.name,
  );
  if (name == null || name.isEmpty || name == p.name) return null;
  try {
    await edits.renamePlaylist(playlistId: p.id, name: name);
    // Pins und „offline aktuell halten“ hat Rust schon umbenannt.
    await AppState.instance.pins.refresh();
    messenger.showSnackBar(SnackBar(content: Text(l.playlistRenamed), behavior: SnackBarBehavior.floating));
    return name;
  } catch (e) {
    messenger.showSnackBar(SnackBar(content: Text('$e'), behavior: SnackBarBehavior.floating));
    return null;
  }
}

/// Löschen mit Rückfrage. `true` = gelöscht.
Future<bool> deletePlaylistFlow(BuildContext context, Playlist p) async {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  final ok = await confirm(
    context,
    title: l.deletePlaylist,
    text: l.deletePlaylistQuestion(p.name),
    confirmLabel: l.delete,
    destructive: true,
  );
  if (!ok) return false;
  try {
    await edits.deletePlaylist(playlistId: p.id);
    await AppState.instance.pins.refresh();
    messenger.showSnackBar(SnackBar(content: Text(l.playlistDeleted(p.name)), behavior: SnackBarBehavior.floating));
    return true;
  } catch (e) {
    messenger.showSnackBar(SnackBar(content: Text('$e'), behavior: SnackBarBehavior.floating));
    return false;
  }
}

/// Blatt „In Ordner verschieben“: vorhandene Ordner, „Neuer Ordner“ und –
/// wenn die Playlist schon in einem liegt – „Aus Ordner nehmen“.
/// Gibt `true` zurück, wenn sich etwas geändert hat.
Future<bool> showMoveToFolderSheet(BuildContext context, List<String> playlistIds) async {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  void toast(String text) => messenger
    ..hideCurrentSnackBar()
    ..showSnackBar(SnackBar(content: Text(text), behavior: SnackBarBehavior.floating));

  final List<organize.PlaylistFolder> folders;
  try {
    folders = await organize.listPlaylistFolders();
  } catch (e) {
    toast('$e');
    return false;
  }
  if (!context.mounted) return false;
  final inFolder = folders.any((f) => f.playlistIds.any(playlistIds.contains));

  Future<bool> move(String? folderId, String name) async {
    try {
      await organize.movePlaylistsToFolder(playlistIds: playlistIds, folderId: folderId);
      toast(folderId == null ? l.removeFromFolder : l.movedToFolder(name));
      return true;
    } catch (e) {
      toast('$e');
      return false;
    }
  }

  final changed = await showModalBottomSheet<bool>(
    context: context,
    useRootNavigator: true,
    showDragHandle: true,
    builder: (sheetContext) => SafeArea(
      child: ListView(
        shrinkWrap: true,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 4),
            child: Text(
              l.moveToFolder,
              style: Theme.of(sheetContext).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.bold),
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            child: Text(
              l.foldersLocalHint,
              style: Theme.of(sheetContext).textTheme.bodySmall?.copyWith(color: Theme.of(sheetContext).hintColor),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.create_new_folder_outlined),
            title: Text(l.newFolder),
            onTap: () async {
              final name = await askName(
                sheetContext,
                title: l.newFolder,
                hint: l.folderName,
                confirm: l.create,
              );
              if (name == null || name.isEmpty) return;
              try {
                final folder = await organize.createPlaylistFolder(name: name);
                final ok = await move(folder.id, folder.name);
                if (sheetContext.mounted) Navigator.of(sheetContext).pop(ok);
              } catch (e) {
                toast('$e');
              }
            },
          ),
          if (inFolder)
            ListTile(
              leading: const Icon(Icons.drive_file_move_rtl_outlined),
              title: Text(l.removeFromFolder),
              onTap: () async {
                final ok = await move(null, '');
                if (sheetContext.mounted) Navigator.of(sheetContext).pop(ok);
              },
            ),
          for (final f in folders)
            ListTile(
              leading: const Icon(Icons.folder_outlined),
              title: Text(f.name),
              subtitle: Text(l.playlistCount(f.playlistIds.length)),
              onTap: () async {
                final ok = await move(f.id, f.name);
                if (sheetContext.mounted) Navigator.of(sheetContext).pop(ok);
              },
            ),
        ],
      ),
    ),
  );
  return changed ?? false;
}

/// Menü einer Playlist (Bibliothek, Ordner). [onChanged] wird nach
/// Umbenennen, Löschen, Ordnerwechsel oder Anpinnen aufgerufen, damit die
/// Liste dahinter neu lädt.
Future<void> showPlaylistMenu(
  BuildContext context,
  Playlist p, {
  VoidCallback? onChanged,
}) {
  final l = L.of(context);
  final app = AppState.instance;
  final pinned = app.pins.isPinned(organize.PinKind.playlist, p.id);
  final editable = canEditPlaylist(p);
  Future<List<Track>> tracks() async => (await rust.playlistDetail(id: p.id)).tracks;

  return showSimpleMenu(
    context,
    title: p.name,
    subtitle: p.owner,
    coverId: p.coverArtId,
    entries: [
      TrackMenuExtra(
        icon: Icons.queue_music,
        label: l.swipeActionName(SwipeAction.addToQueue),
        onTap: () => runSwipeAction(context, SwipeAction.addToQueue, tracks: tracks),
      ),
      TrackMenuExtra(
        icon: Icons.download_outlined,
        label: l.swipeActionName(SwipeAction.download),
        onTap: () => runSwipeAction(context, SwipeAction.download, tracks: tracks),
      ),
      TrackMenuExtra(
        icon: pinned ? Icons.push_pin : Icons.push_pin_outlined,
        label: pinned ? l.unpin : l.pin,
        onTap: () async {
          await runSwipeAction(
            context,
            SwipeAction.togglePin,
            tracks: tracks,
            pin: (kind: organize.PinKind.playlist, id: p.id, name: p.name, coverArtId: p.coverArtId),
          );
          onChanged?.call();
        },
      ),
      TrackMenuExtra(
        icon: Icons.drive_file_move_outlined,
        label: l.moveToFolder,
        onTap: () async {
          if (await showMoveToFolderSheet(context, [p.id])) onChanged?.call();
        },
      ),
      if (editable) ...[
        TrackMenuExtra(
          icon: Icons.edit_outlined,
          label: l.renamePlaylist,
          onTap: () async {
            if (await renamePlaylistFlow(context, p) != null) onChanged?.call();
          },
        ),
        TrackMenuExtra(
          icon: Icons.delete_outline,
          label: l.deletePlaylist,
          onTap: () async {
            if (await deletePlaylistFlow(context, p)) onChanged?.call();
          },
        ),
      ],
    ],
  );
}

/// Dialog mit einem Textfeld. Eigene Klasse, damit der Textcontroller
/// sauber mit dem Dialog entsorgt wird (sonst Speicherleck beim Schließen).
class _NameDialog extends StatefulWidget {
  const _NameDialog({required this.title, required this.hint, required this.confirm, required this.initial});

  final String title;
  final String hint;
  final String confirm;
  final String initial;

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  late final _controller = TextEditingController(text: widget.initial)
    ..selection = TextSelection(baseOffset: 0, extentOffset: widget.initial.length);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() => Navigator.of(context).pop(_controller.text.trim());

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    return AlertDialog(
      title: Text(widget.title),
      content: TextField(
        controller: _controller,
        autofocus: true,
        textInputAction: TextInputAction.done,
        onSubmitted: (_) => _submit(),
        decoration: InputDecoration(hintText: widget.hint),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(l.cancel)),
        FilledButton(onPressed: _submit, child: Text(widget.confirm)),
      ],
    );
  }
}
