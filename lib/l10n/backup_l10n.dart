import '../l10n.dart';

/// Texte für Sichern und Wiederherstellen (Roadmap Punkt 7).
///
/// Als Erweiterung von [L] in eigener Datei (wie die anderen Bereiche),
/// damit `l10n.dart` nicht für jeden neuen Text angefasst werden muss.
///
/// Leitlinie: klar sagen, was im Backup steht und was NICHT – vor allem, dass
/// keine Passwörter darin sind und man sich danach neu anmeldet.
extension BackupL10n on L {
  String get backupSection => t('Sichern', 'Backup');
  String get backupTitle => t('Automatisches Backup', 'Automatic backup');
  String get backupIntro => t(
    'Nocturne kann Hörverlauf, Jahresrückblicke, Einstellungen, EQ-Profile, '
        'Smart-Playlists, Pins und Playlist-Ordner einmal am Tag in einen Ordner '
        'deiner Wahl sichern – zum Beispiel für ein neues Handy.',
    'Nocturne can back up your listening history, year reviews, settings, EQ '
        'profiles, smart playlists, pins and playlist folders once a day to a '
        'folder of your choice – for example for a new phone.',
  );
  String get backupNotIncluded => t(
    'Nicht enthalten: Downloads und Passwörter. Nach dem Wiederherstellen '
        'meldest du dich neu an.',
    'Not included: downloads and passwords. After restoring you sign in again.',
  );
  String get backupChooseFolder => t('Ordner wählen', 'Choose folder');
  String get backupChangeFolder => t('Anderen Ordner wählen', 'Choose another folder');
  String get backupFolder => t('Ordner', 'Folder');
  String get backupNoFolder => t('Kein Ordner gewählt', 'No folder chosen');
  String get backupAutoDaily => t('Automatisch (einmal am Tag)', 'Automatically (once a day)');
  String get backupAutoHint => t(
    'Nur wenn sich etwas geändert hat und der Akku nicht knapp ist.',
    'Only when something changed and the battery is not low.',
  );
  String get backupNow => t('Jetzt sichern', 'Back up now');
  String get backupRunning => t('Wird gesichert …', 'Backing up …');
  String get backupDone => t('Backup gespeichert', 'Backup saved');
  String get backupLast => t('Letztes Backup', 'Last backup');
  String get backupNever => t('noch keines', 'none yet');
  String get backupForget => t('Ordner nicht mehr verwenden', 'Stop using this folder');

  String get restoreTitle => t('Aus Backup wiederherstellen', 'Restore from backup');
  String get restoreChoose => t('Welchen Stand wiederherstellen?', 'Which backup do you want to restore?');
  String get restoreNone => t(
    'In diesem Ordner liegt kein Nocturne-Backup.',
    'There is no Nocturne backup in this folder.',
  );
  String restoreConfirm(String when) => t(
    'Stand vom $when wiederherstellen? Hörverlauf, Einstellungen, Pins und '
        'Smart-Playlists auf diesem Gerät werden dabei ersetzt.',
    'Restore the backup from $when? Listening history, settings, pins and '
        'smart playlists on this device will be replaced.',
  );
  String get restoreAction => t('Wiederherstellen', 'Restore');
  String get restoreRunning => t('Wird wiederhergestellt …', 'Restoring …');
  String get restoreDone => t('Wiederhergestellt', 'Restored');
  String get restoreDoneLogin => t(
    'Wiederhergestellt. Melde dich jetzt bei deinem Server an.',
    'Restored. Now sign in to your server.',
  );

  // ---- Erster Start ----
  String get onboardingBackupTitle => t('Deine Daten sichern?', 'Back up your data?');
  String get onboardingSetUp => t('Backup einrichten', 'Set up backup');
  String get onboardingRestore => t('Aus Backup wiederherstellen', 'Restore from backup');
  String get onboardingSkip => t('Überspringen', 'Skip');
  String get onboardingLater => t(
    'Du kannst das jederzeit in den Einstellungen ändern.',
    'You can change this any time in the settings.',
  );
  String get onboardingContinue => t('Weiter', 'Continue');

  /// Verständlicher Satz zu einem Fehlercode aus Android/Rust.
  String backupError(String code) {
    if (code.startsWith('corrupt')) {
      return t(
        'Die Datei ist beschädigt oder unvollständig. Es wurde nichts geändert.',
        'The file is damaged or incomplete. Nothing was changed.',
      );
    }
    if (code.startsWith('failed')) {
      return t(
        'Wiederherstellen fehlgeschlagen. Es wurde nichts geändert.',
        'Restoring failed. Nothing was changed.',
      );
    }
    return switch (code) {
      'not_backup' => t(
        'Das ist kein Nocturne-Backup. Es wurde nichts geändert.',
        'This is not a Nocturne backup. Nothing was changed.',
      ),
      'too_new' => t(
        'Dieses Backup stammt von einer neueren App-Version. Bitte Nocturne aktualisieren.',
        'This backup comes from a newer app version. Please update Nocturne.',
      ),
      'folder_missing' => t(
        'Kein Zugriff mehr auf den Backup-Ordner. Bitte den Ordner neu wählen.',
        'No access to the backup folder any more. Please choose the folder again.',
      ),
      'no_folder' => t('Bitte zuerst einen Ordner wählen.', 'Please choose a folder first.'),
      'no_space' => t(
        'Nicht genug Speicherplatz für das Backup.',
        'Not enough storage space for the backup.',
      ),
      'not_found' => t('Backup nicht gefunden.', 'Backup not found.'),
      'read_failed' => t('Backup konnte nicht gelesen werden.', 'Could not read the backup.'),
      _ => t('Backup fehlgeschlagen.', 'Backup failed.'),
    };
  }
}
