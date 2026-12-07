import '../l10n.dart';

/// Texte für Radiosender (Live-Streams, Roadmap Punkt 2b).
///
/// NICHT verwechseln mit `radio_l10n.dart`: Dort geht es um das "Titel-Radio"
/// aus ähnlichen Titeln. Die Namen hier beginnen deshalb mit `station`.
extension StationsL10n on L {
  String get stationsTitle => t('Radiosender', 'Radio stations');
  String get stationLive => t('Live', 'Live');
  String get stationNew => t('Neuer Radiosender', 'New radio station');
  String get stationEditTitle => t('Radiosender bearbeiten', 'Edit radio station');
  String get stationName => t('Name', 'Name');
  String get stationStreamUrl => t('Stream-Adresse', 'Stream address');
  String get stationStreamUrlHint => 'https://…';
  String get stationHomepage => t('Webseite (optional)', 'Website (optional)');
  String get stationNameMissing => t('Bitte einen Namen eingeben.', 'Please enter a name.');
  String get stationUrlInvalid => t(
    'Die Adresse muss mit http:// oder https:// beginnen.',
    'The address must start with http:// or https://.',
  );
  String get stationUrlUnreachable => t(
    'Die Adresse antwortet nicht.',
    'The address does not respond.',
  );
  String get stationUrlNotAudio => t(
    'Unter der Adresse kommt kein Audio-Stream.',
    'There is no audio stream at this address.',
  );
  String get stationChecking => t('Adresse wird geprüft …', 'Checking address …');
  String get stationSaveAnyway => t('Trotzdem speichern', 'Save anyway');
  String get stationSaved => t('Sender gespeichert', 'Station saved');
  String get stationDeleted => t('Sender gelöscht', 'Station deleted');
  String stationDeleteConfirm(String name) => t(
    '„$name“ wird auf dem Server gelöscht – für alle Nutzer.',
    '"$name" will be deleted on the server – for all users.',
  );
  String get stationNotAllowed => t(
    'Der Server erlaubt das nur Admin-Konten.',
    'The server only allows admin accounts to do this.',
  );
  String get stationStop => t('Radio beenden', 'Stop radio');
  String get stationError => t(
    'Der Sender ist gerade nicht erreichbar.',
    'The station cannot be reached right now.',
  );
  String get stationConnecting => t('Verbinde …', 'Connecting …');
  String stationListened(String time) => t('$time gehört', '$time listened');
  String get stationNewPlaylistChoice => t('Neue Playlist', 'New playlist');
}
