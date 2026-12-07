/// Bausteine für Radiosender in der Bibliothek (Roadmap Punkt 2b): die Zeile
/// eines Senders, ihr Menü, der Dialog zum Anlegen/Ändern und das Löschen mit
/// Rückfrage.
///
/// Ändern darf nur, wer es auf dem Server auch kann (Navidrome: Admin) – sonst
/// erscheinen die Menüpunkte gar nicht.
library;

import 'package:flutter/material.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/stations_l10n.dart';
import '../../src/rust/api/models.dart';
import '../../src/rust/api/stations.dart' as rust;
import '../actions.dart';
import 'album_widgets.dart' show kCollectionRowHeight;
import 'context_menu.dart';

/// Eine Zeile "Sender". Offline ausgegraut: Live-Radio braucht Netz.
class StationRow extends StatelessWidget {
  const StationRow({super.key, required this.station});

  final Station station;

  void _menu(BuildContext context, L l) => showSimpleMenu(
    context,
    title: station.name,
    subtitle: station.streamUrl,
    entries: [
      TrackMenuExtra(
        icon: Icons.edit_outlined,
        label: l.edit,
        onTap: () => showStationDialog(context, station: station),
      ),
      TrackMenuExtra(
        icon: Icons.delete_outline,
        label: l.delete,
        onTap: () => confirmDeleteStation(context, station),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final theme = Theme.of(context);
    final app = AppState.instance;
    // Nur diese Zeile hört auf Netz, Player und Hörzeit.
    return ListenableBuilder(
      listenable: Listenable.merge([app.offline, app.player, app.stations]),
      builder: (context, _) {
        final offline = app.offline.value;
        final current = app.player.live?.id == station.id;
        final canEdit = app.stations.canEdit && !offline;
        final secs = app.stations.listenedSecs(station.id);
        return Opacity(
          opacity: offline ? 0.4 : 1,
          child: InkWell(
            onTap: () {
              if (offline) {
                showToast(context, l.offlineNotAvailable);
                return;
              }
              app.player.playStation(station.id, station.name).catchError((Object e) {
                if (context.mounted) showToast(context, '$e');
              });
            },
            onLongPress: canEdit ? () => _menu(context, l) : null,
            child: SizedBox(
              height: kCollectionRowHeight,
              child: Padding(
                padding: EdgeInsets.only(left: 16, right: canEdit ? 4 : 16),
                child: Row(
                  children: [
                    Container(
                      width: 48,
                      height: 48,
                      decoration: BoxDecoration(
                        color: theme.colorScheme.surfaceContainerHighest,
                        borderRadius: BorderRadius.circular(6),
                      ),
                      child: Icon(Icons.radio, color: theme.colorScheme.primary),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            station.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodyLarge?.copyWith(
                              color: current ? theme.colorScheme.primary : null,
                            ),
                          ),
                          const SizedBox(height: 2),
                          Text(
                            secs > 0
                                ? '${l.stationLive} · ${l.stationListened(rust.formatListenTime(secs: secs))}'
                                : l.stationLive,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: theme.colorScheme.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    ),
                    if (canEdit)
                      IconButton(
                        tooltip: l.edit,
                        icon: const Icon(Icons.more_vert),
                        onPressed: () => _menu(context, l),
                      ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Löschen nur nach Rückfrage (die Sender gehören allen Nutzern des Servers).
Future<void> confirmDeleteStation(BuildContext context, Station station) async {
  final l = L.of(context);
  // Vor dem Warten merken: Die Zeile kann beim Neuladen verschwinden.
  final messenger = ScaffoldMessenger.of(context);
  final ok = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      title: Text(l.delete),
      content: Text(l.stationDeleteConfirm(station.name)),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context, false), child: Text(l.cancel)),
        FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(l.delete)),
      ],
    ),
  );
  if (ok != true) return;
  String message;
  try {
    final result = await AppState.instance.stations.delete(station.id);
    message = result == rust.StationWrite.done ? l.stationDeleted : l.stationNotAllowed;
  } catch (e) {
    message = '$e';
  }
  messenger.showSnackBar(SnackBar(content: Text(message)));
}

/// Öffnet den Dialog zum Anlegen ([station] = null) oder Ändern.
Future<void> showStationDialog(BuildContext context, {Station? station}) async {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  final saved = await showDialog<bool>(
    context: context,
    builder: (_) => _StationDialog(station: station),
  );
  if (saved == true) messenger.showSnackBar(SnackBar(content: Text(l.stationSaved)));
}

class _StationDialog extends StatefulWidget {
  const _StationDialog({this.station});

  final Station? station;

  @override
  State<_StationDialog> createState() => _StationDialogState();
}

class _StationDialogState extends State<_StationDialog> {
  late final _name = TextEditingController(text: widget.station?.name);
  late final _url = TextEditingController(text: widget.station?.streamUrl);
  late final _home = TextEditingController(text: widget.station?.homePageUrl);

  bool _busy = false;
  String? _error;

  /// Die Prüfung ist fehlgeschlagen, der Nutzer darf trotzdem speichern.
  /// WARUM? Sehr alte Sender antworten nicht ganz nach HTTP-Regeln und
  /// spielen trotzdem; die Prüfung soll sie nicht aussperren.
  bool _mayForce = false;

  @override
  void dispose() {
    _name.dispose();
    _url.dispose();
    _home.dispose();
    super.dispose();
  }

  /// Eingaben geändert -> altes Prüfergebnis gilt nicht mehr.
  void _changed(String _) {
    if (_error == null && !_mayForce) return;
    setState(() {
      _error = null;
      _mayForce = false;
    });
  }

  Future<void> _save({bool force = false}) async {
    final l = L.of(context);
    final name = _name.text.trim();
    final url = _url.text.trim();
    final home = _home.text.trim();
    if (name.isEmpty) {
      setState(() => _error = l.stationNameMissing);
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      if (!force) {
        // Erst prüfen, ob unter der Adresse wirklich Ton kommt.
        final check = await rust.checkStationUrl(url: url);
        if (!mounted) return;
        final problem = switch (check) {
          rust.StationCheck.playable => null,
          rust.StationCheck.unreachable => l.stationUrlUnreachable,
          rust.StationCheck.notAudio => l.stationUrlNotAudio,
          rust.StationCheck.invalidUrl => l.stationUrlInvalid,
        };
        if (problem != null) {
          setState(() {
            _busy = false;
            _error = problem;
            // Eine ungültige Adresse lässt sich nicht erzwingen.
            _mayForce = check != rust.StationCheck.invalidUrl;
          });
          return;
        }
      }
      final result = await AppState.instance.stations.save(
        id: widget.station?.id,
        name: name,
        streamUrl: url,
        homePageUrl: home.isEmpty ? null : home,
      );
      if (!mounted) return;
      if (result == rust.StationWrite.done) {
        Navigator.of(context).pop(true);
        return;
      }
      setState(() {
        _busy = false;
        _error = l.stationNotAllowed;
        _mayForce = false;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = '$e';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final theme = Theme.of(context);
    return AlertDialog(
      title: Text(widget.station == null ? l.stationNew : l.stationEditTitle),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: _name,
              autofocus: widget.station == null,
              enabled: !_busy,
              textInputAction: TextInputAction.next,
              onChanged: _changed,
              decoration: InputDecoration(labelText: l.stationName),
            ),
            TextField(
              controller: _url,
              enabled: !_busy,
              keyboardType: TextInputType.url,
              autocorrect: false,
              textInputAction: TextInputAction.next,
              onChanged: _changed,
              decoration: InputDecoration(
                labelText: l.stationStreamUrl,
                hintText: l.stationStreamUrlHint,
              ),
            ),
            TextField(
              controller: _home,
              enabled: !_busy,
              keyboardType: TextInputType.url,
              autocorrect: false,
              onChanged: _changed,
              decoration: InputDecoration(labelText: l.stationHomepage),
            ),
            if (_busy)
              Padding(
                padding: const EdgeInsets.only(top: 12),
                child: Column(
                  children: [
                    const LinearProgressIndicator(),
                    const SizedBox(height: 8),
                    Text(l.stationChecking, style: theme.textTheme.bodySmall),
                  ],
                ),
              ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(top: 12),
                child: Text(_error!, style: TextStyle(color: theme.colorScheme.error)),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.of(context).pop(false), child: Text(l.cancel)),
        if (_mayForce)
          TextButton(
            onPressed: _busy ? null : () => _save(force: true),
            child: Text(l.stationSaveAnyway),
          ),
        FilledButton(onPressed: _busy ? null : _save, child: Text(l.save)),
      ],
    );
  }
}
