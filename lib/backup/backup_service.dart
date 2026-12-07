import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../app_state.dart';
import '../prefs.dart';
import '../src/rust/api/library.dart' as rust;
import '../src/rust/api/settings.dart';

/// Merkzettel: Die Frage nach dem Backup beim ersten Start wurde beantwortet
/// (eingerichtet, wiederhergestellt oder übersprungen).
const kBackupOnboardingPref = 'onboarding.backup';

/// Stand des Backups, wie Android ihn meldet.
@immutable
class BackupStatus {
  const BackupStatus({
    this.folder,
    this.hasFolder = false,
    this.auto = false,
    this.lastOk,
    this.lastError,
  });

  /// Anzeigename des Ordners (z. B. „Documents“), falls ermittelbar.
  final String? folder;
  final bool hasFolder;
  final bool auto;
  final DateTime? lastOk;

  /// Fehlercode des letzten Laufs, `null` = letzter Lauf in Ordnung.
  final String? lastError;

  factory BackupStatus.fromMap(Map<Object?, Object?>? m) {
    if (m == null) return const BackupStatus();
    final ok = (m['lastOkMs'] as num?)?.toInt() ?? 0;
    return BackupStatus(
      folder: m['folder'] as String?,
      hasFolder: m['hasFolder'] == true,
      auto: m['auto'] == true,
      lastOk: ok > 0 ? DateTime.fromMillisecondsSinceEpoch(ok) : null,
      lastError: m['lastError'] as String?,
    );
  }
}

/// Ein Backup im gewählten Ordner.
@immutable
class BackupEntry {
  const BackupEntry({required this.name, required this.modified});
  final String name;
  final DateTime modified;
}

/// Dart-Seite des Backups (Roadmap Punkt 7). Die Arbeit machen Android
/// (`BackupManager.kt`: Ordner, Dateien, Tagesauftrag) und der Rust-Kern
/// (`core/backup.rs`: Inhalt, Prüfen, Einspielen). Hier nur der Kanal und das
/// Neuladen der Oberfläche nach dem Wiederherstellen.
class BackupService {
  BackupService._();
  static final BackupService instance = BackupService._();

  static const _channel = MethodChannel('musicplayer/backup');

  /// Aktueller Stand; die Einstellungen hören darauf.
  final ValueNotifier<BackupStatus> status = ValueNotifier(const BackupStatus());

  Future<BackupStatus> refresh() => _update(_channel.invokeMapMethod('status'));

  /// Öffnet die System-Ordnerauswahl. `false` = abgebrochen.
  Future<bool> pickFolder() async {
    final map = await _channel.invokeMapMethod<Object?, Object?>('pickFolder');
    if (map == null) return false;
    status.value = BackupStatus.fromMap(map);
    return true;
  }

  Future<BackupStatus> setAuto(bool enabled) =>
      _update(_channel.invokeMapMethod('setAuto', {'enabled': enabled}));

  /// Schreibt sofort ein Backup. Ein Fehler steht danach in [BackupStatus.lastError].
  Future<BackupStatus> backupNow() => _update(_channel.invokeMapMethod('backupNow'));

  Future<BackupStatus> forgetFolder() => _update(_channel.invokeMapMethod('forgetFolder'));

  Future<List<BackupEntry>> list() async {
    final raw = await _channel.invokeListMethod<Map<Object?, Object?>>('listBackups') ?? const [];
    return [
      for (final m in raw)
        BackupEntry(
          name: m['name'] as String,
          modified: DateTime.fromMillisecondsSinceEpoch((m['modifiedMs'] as num?)?.toInt() ?? 0),
        ),
    ];
  }

  /// Spielt ein Backup ein. `null` = geklappt, sonst ein Fehlercode (siehe
  /// `BackupL10n.backupError`). Bei einem Fehler ist nichts verändert.
  Future<String?> restore(String name) async {
    final error = await _channel.invokeMethod<String>('restore', {'name': name});
    if (error == null) await _reloadAfterRestore();
    await refresh().catchError((_) => status.value);
    return error;
  }

  Future<BackupStatus> _update(Future<Map<Object?, Object?>?> call) async {
    final next = BackupStatus.fromMap(await call);
    status.value = next;
    return next;
  }

  /// Nach dem Wiederherstellen hat Rust neue Einstellungen, neue Pins und
  /// neue Merkzettel. Die Oberfläche hält Kopien davon – die werden hier neu
  /// geladen, damit sie nicht den alten Stand zeigen (oder ihn gar beim
  /// nächsten Speichern zurückschreiben).
  Future<void> _reloadAfterRestore() async {
    final app = AppState.instance;
    final settings = getSettings();
    app.settings.value = settings;
    app.recomputeOffline();
    await app.downloads.configure(settings).catchError((_) {});
    await Prefs.instance.reload();
    // Die Frage beim ersten Start gilt als beantwortet – auch wenn das
    // Backup von einem Gerät stammt, auf dem sie nie gestellt wurde.
    Prefs.instance.set(kBackupOnboardingPref, 'done');
    await app.pins.load();
    // Auch der Hörverlauf wurde ersetzt.
    app.historyChanged.value++;
    // Crossfade-Dauer aus dem Backup auch dem Wiedergabe-Dienst geben (er
    // merkt sich seinen eigenen Wert für die Wiedergabe ohne Oberfläche).
    await app.player
        .setCrossfade(app.player.crossfadeSeconds)
        .catchError((_) {});
    // Klang (EQ & Co.) kam ebenfalls aus dem Backup. WARUM melden? Der
    // Dienst entscheidet daran, ob Hardware-Offload an bleiben darf (Akku)
    // oder für die Effektkette aus muss. Ohne diese Meldung liefe nach dem
    // Einspielen z. B. ein EQ ins Leere (Offload noch an) oder Offload bliebe
    // unnötig aus – bis der Nutzer zufällig den Equalizer öffnet.
    await app.player.notifyDspChanged().catchError((_) {});
    // Bewertungen/Favoriten aus dem Backup, die noch zum Server müssen.
    if (rust.isLoggedIn()) await app.syncPendingEdits();
  }
}
