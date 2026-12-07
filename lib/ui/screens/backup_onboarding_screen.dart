import 'package:flutter/material.dart';

import '../../backup/backup_service.dart';
import '../../l10n.dart';
import '../../l10n/backup_l10n.dart';
import '../../prefs.dart';
import '../actions.dart';
import '../widgets/backup_settings.dart';

/// Frage beim ersten Start (Roadmap Punkt 7): Backup einrichten, aus einem
/// Backup wiederherstellen – oder überspringen.
///
/// Erscheint VOR der Anmeldung, damit man auf einem neuen Handy zuerst den
/// alten Stand zurückholt und sich danach anmeldet (Anmeldedaten stehen
/// bewusst nicht im Backup). Ist die Frage einmal beantwortet
/// ([kBackupOnboardingPref]), kommt sie nie wieder; alles Weitere geht in den
/// Einstellungen unter „Sichern“.
class BackupOnboardingScreen extends StatefulWidget {
  const BackupOnboardingScreen({super.key});

  @override
  State<BackupOnboardingScreen> createState() => _BackupOnboardingScreenState();
}

class _BackupOnboardingScreenState extends State<BackupOnboardingScreen> {
  final _service = BackupService.instance;
  bool _busy = false;

  /// Frage beantwortet: `main.dart` hört auf [Prefs] und zeigt danach die
  /// Anmeldung bzw. die App.
  void _finish() => Prefs.instance.set(kBackupOnboardingPref, 'done');

  Future<void> _guard(Future<void> Function() action) async {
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

  /// Ordner wählen und das tägliche Backup einschalten.
  Future<void> _setUp() async {
    if (!await _service.pickFolder()) return;
    await _service.setAuto(true);
    // Liegt im gewählten Ordner schon ein Backup (z. B. vom alten Handy)?
    // Dann gleich anbieten, es zurückzuholen, statt es nach und nach durch
    // neue, leere Stände zu verdrängen.
    final existing = await _service.list();
    if (!mounted) return;
    if (existing.isNotEmpty) {
      await restoreFlow(context);
      if (!mounted) return;
    }
    _finish();
  }

  /// Aus einem Backup wiederherstellen. Der Ordner wird dabei gleich für das
  /// tägliche Backup übernommen (abschaltbar in den Einstellungen).
  Future<void> _restore() async {
    final restored = await restoreFlow(context, forceChooseFolder: true);
    if (!restored) return;
    await _service.setAuto(true);
    _finish();
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final text = Theme.of(context).textTheme;
    return Scaffold(
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(24, 48, 24, 24),
          children: [
            Icon(
              Icons.cloud_done_outlined,
              size: 56,
              color: Theme.of(context).colorScheme.primary,
            ),
            const SizedBox(height: 24),
            Text(l.onboardingBackupTitle, style: text.headlineSmall),
            const SizedBox(height: 16),
            Text(l.backupIntro, style: text.bodyLarge),
            const SizedBox(height: 12),
            Text(l.backupNotIncluded, style: text.bodyMedium),
            const SizedBox(height: 32),
            FilledButton.icon(
              onPressed: _busy ? null : () => _guard(_setUp),
              icon: const Icon(Icons.folder_open),
              label: Text(l.onboardingSetUp),
            ),
            const SizedBox(height: 12),
            OutlinedButton.icon(
              onPressed: _busy ? null : () => _guard(_restore),
              icon: const Icon(Icons.settings_backup_restore),
              label: Text(l.onboardingRestore),
            ),
            const SizedBox(height: 12),
            TextButton(
              onPressed: _busy ? null : _finish,
              child: Text(l.onboardingSkip),
            ),
            const SizedBox(height: 16),
            if (_busy) const Center(child: CircularProgressIndicator()),
            Text(
              l.onboardingLater,
              style: text.bodySmall,
              textAlign: TextAlign.center,
            ),
          ],
        ),
      ),
    );
  }
}
