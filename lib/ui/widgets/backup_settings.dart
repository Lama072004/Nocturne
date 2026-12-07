import 'package:flutter/material.dart';

import '../../backup/backup_service.dart';
import '../../l10n.dart';
import '../../l10n/backup_l10n.dart';
import '../actions.dart';

/// Abschnitt „Sichern“ in den Einstellungen (Roadmap Punkt 7) und der
/// gemeinsame Ablauf „Aus Backup wiederherstellen“, den auch die Frage beim
/// ersten Start benutzt.
///
/// Zeigt: Ordner, Schalter „Automatisch“, „Jetzt sichern“, Zeitpunkt des
/// letzten Backups und – falls der letzte Lauf scheiterte – den Grund.
class BackupSettings extends StatefulWidget {
  const BackupSettings({super.key});

  @override
  State<BackupSettings> createState() => _BackupSettingsState();
}

class _BackupSettingsState extends State<BackupSettings> {
  final _service = BackupService.instance;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    // Einmal beim Öffnen; der nächtliche Auftrag kann den Stand inzwischen
    // geändert haben. Kein Timer: Wer länger wartet, öffnet die Seite neu.
    _service.refresh().catchError((_) => _service.status.value);
  }

  Future<void> _run(Future<void> Function() action) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await action();
    } catch (_) {
      if (mounted) showToast(context, L.of(context).backupError('failed'));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    return ValueListenableBuilder<BackupStatus>(
      valueListenable: _service.status,
      builder: (context, s, _) {
        final last = s.lastOk;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ListTile(
              leading: const Icon(Icons.folder_outlined),
              title: Text(l.backupFolder),
              subtitle: Text(
                s.hasFolder ? (s.folder ?? l.backupFolder) : l.backupNoFolder,
              ),
              trailing: TextButton(
                onPressed: _busy
                    ? null
                    : () => _run(() async => _service.pickFolder()),
                child: Text(
                  s.hasFolder ? l.backupChangeFolder : l.backupChooseFolder,
                ),
              ),
            ),
            SwitchListTile(
              title: Text(l.backupAutoDaily),
              subtitle: Text(l.backupAutoHint),
              value: s.auto && s.hasFolder,
              onChanged: !s.hasFolder || _busy
                  ? null
                  : (v) => _run(() async => _service.setAuto(v)),
            ),
            ListTile(
              leading: const Icon(Icons.history),
              title: Text(l.backupLast),
              subtitle: Text(last == null ? l.backupNever : formatWhen(context, last)),
              trailing: _busy
                  ? const SizedBox(
                      width: 24,
                      height: 24,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : FilledButton.tonal(
                      onPressed: !s.hasFolder
                          ? null
                          : () => _run(() async {
                              final next = await _service.backupNow();
                              if (!context.mounted) return;
                              showToast(
                                context,
                                next.lastError == null
                                    ? l.backupDone
                                    : l.backupError(next.lastError!),
                              );
                            }),
                      child: Text(l.backupNow),
                    ),
            ),
            // Fehler des letzten Laufs sichtbar machen – auch vom nächtlichen
            // Auftrag, den der Nutzer sonst nie mitbekäme.
            if (s.lastError != null)
              ListTile(
                leading: Icon(
                  Icons.error_outline,
                  color: Theme.of(context).colorScheme.error,
                ),
                title: Text(
                  l.backupError(s.lastError!),
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ),
            ListTile(
              leading: const Icon(Icons.settings_backup_restore),
              title: Text(l.restoreTitle),
              enabled: !_busy,
              onTap: () => _run(() => restoreFlow(context)),
            ),
            if (s.hasFolder)
              ListTile(
                leading: const Icon(Icons.link_off),
                title: Text(l.backupForget),
                enabled: !_busy,
                onTap: () => _run(() async => _service.forgetFolder()),
              ),
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: Text(
                l.backupNotIncluded,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          ],
        );
      },
    );
  }
}

/// Datum und Uhrzeit in der Sprache des Geräts (ohne zusätzliches Paket).
String formatWhen(BuildContext context, DateTime when) {
  final m = MaterialLocalizations.of(context);
  return '${m.formatMediumDate(when)}, ${m.formatTimeOfDay(TimeOfDay.fromDateTime(when))}';
}

/// Ablauf „Aus Backup wiederherstellen“: Ordner (falls noch keiner gewählt),
/// Stand auswählen, Rückfrage, einspielen. Gibt `true` zurück, wenn
/// wiederhergestellt wurde.
///
/// Die Rückfrage ist Pflicht: Wiederherstellen ERSETZT Hörverlauf,
/// Einstellungen, Pins usw. auf diesem Gerät.
Future<bool> restoreFlow(BuildContext context, {bool forceChooseFolder = false}) async {
  final l = L.of(context);
  final service = BackupService.instance;
  final status = await service.refresh().catchError((_) => service.status.value);
  if (!status.hasFolder || forceChooseFolder) {
    if (!await service.pickFolder()) return false;
  }
  final entries = await service.list();
  if (!context.mounted) return false;
  if (entries.isEmpty) {
    showToast(context, l.restoreNone);
    return false;
  }

  final chosen = await showModalBottomSheet<BackupEntry>(
    context: context,
    showDragHandle: true,
    builder: (sheet) => SafeArea(
      child: ListView(
        shrinkWrap: true,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            child: Text(l.restoreChoose, style: Theme.of(sheet).textTheme.titleMedium),
          ),
          for (final e in entries)
            ListTile(
              leading: const Icon(Icons.restore),
              title: Text(formatWhen(sheet, e.modified)),
              subtitle: Text(e.name),
              onTap: () => Navigator.of(sheet).pop(e),
            ),
        ],
      ),
    ),
  );
  if (chosen == null || !context.mounted) return false;

  final ok = await showDialog<bool>(
    context: context,
    builder: (dialog) => AlertDialog(
      title: Text(l.restoreTitle),
      content: Text(l.restoreConfirm(formatWhen(dialog, chosen.modified))),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(dialog).pop(false),
          child: Text(l.t('Abbrechen', 'Cancel')),
        ),
        FilledButton(
          onPressed: () => Navigator.of(dialog).pop(true),
          child: Text(l.restoreAction),
        ),
      ],
    ),
  );
  if (ok != true || !context.mounted) return false;

  showToast(context, l.restoreRunning);
  final error = await service.restore(chosen.name);
  if (!context.mounted) return error == null;
  showToast(context, error == null ? l.restoreDone : l.backupError(error));
  return error == null;
}
