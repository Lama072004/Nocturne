import '../l10n.dart';

/// Texte für Radio, Autoplay und „Auf anderem Gerät weiterhören“
/// (Roadmap-Punkte 2 und 3).
///
/// Als Erweiterung von [L] in eigener Datei (wie die anderen Bereiche),
/// damit `l10n.dart` nicht für jeden neuen Text angefasst werden muss.
///
/// Leitlinie: EHRLICH benennen, was passiert. Liefert der Server keine
/// ähnlichen Titel, sagt der Hinweis „gleiches Genre“ oder „zufällig“ statt
/// so zu tun, als wäre es ähnliche Musik.
extension RadioL10n on L {
  // ---- Radio ----
  String get radio => t('Radio starten', 'Start radio');
  String radioName(String name) => t('Radio: $name', 'Radio: $name');
  String get radioLoading => t('Radio wird zusammengestellt …', 'Building radio …');
  String get radioSimilar => t('Ähnliche Titel vom Server', 'Similar tracks from the server');
  String get radioEmpty => t(
    'Für dieses Radio wurden keine Titel gefunden.',
    'No tracks found for this radio.',
  );
  String get radioEmptyOffline => t(
    'Offline gibt es nur heruntergeladene Titel – davon passt keiner.',
    'Offline only downloaded tracks are available – none of them fit.',
  );
  String get radioFailed => t('Radio konnte nicht starten', 'Radio could not start');

  /// Hinweis, wenn (auch) Ersatz verwendet wurde. [parts] sind die Namen der
  /// Ersatzquellen („gleiches Genre“, …), in der Reihenfolge ihrer Nutzung.
  String radioFallback(List<String> parts, {required bool hadSimilar, required bool offline}) {
    final list = parts.join(', ');
    if (offline) {
      return t('Offline aus deinen Downloads: $list', 'Offline from your downloads: $list');
    }
    return hadSimilar
        ? t('Zu wenig ähnliche Titel, ergänzt um: $list', 'Not enough similar tracks, added: $list')
        : t(
            'Der Server liefert keine ähnlichen Titel – stattdessen: $list',
            'The server has no similar tracks – instead: $list',
          );
  }

  String get sourceSameGenre => t('gleiches Genre', 'same genre');
  String get sourceSameArtist => t('gleicher Künstler', 'same artist');
  String get sourceRandom => t('zufällig aus der Bibliothek', 'random from the library');

  // ---- Autoplay (Einstellungen) ----
  String get autoplaySection => t('Autoplay', 'Autoplay');
  String get autoplay => t('Autoplay', 'Autoplay');
  String get autoplayHint => t(
    'Wenn der letzte Titel der Warteschlange läuft, kommen passende Titel dazu. Nicht bei „Wiederholen“; offline nur aus Downloads.',
    'When the last track in the queue starts, matching tracks are added. Not while repeating; offline only from downloads.',
  );
  String get autoplayCount => t('Anzahl', 'Count');
  String autoplayCountValue(int n) => t('$n Titel', '$n tracks');
  String get autoplayAlbums => t('Ganze Alben', 'Whole albums');
  String get autoplayAlbumsHint => t(
    'Statt einzelner Titel komplette Alben anhängen (mindestens die Anzahl oben).',
    'Append complete albums instead of single tracks (at least the count above).',
  );
  String get autoplayStrategy => t('Auswahl', 'Selection');
  String get autoplaySimilar => t('Ähnlich', 'Similar');
  String get autoplaySimilarHint => t(
    'Ähnliche Titel vom Server, sonst gleiches Genre, dann gleicher Künstler, dann zufällig.',
    'Similar tracks from the server, else same genre, then same artist, then random.',
  );
  String get autoplayRandom => t('Zufällig aus der Bibliothek', 'Random from the library');
  String get autoplayAllowDuplicates => t('Doppelte erlauben', 'Allow duplicates');
  String get autoplayAllowDuplicatesHint => t(
    'Auch Titel anhängen, die schon in der Warteschlange stehen.',
    'Also add tracks that are already in the queue.',
  );
  String get autoplayOnlySimilar => t('Nur ähnliche', 'Only similar');
  String get autoplayOnlySimilarHint => t(
    'Wirklich nur ähnliche Titel vom Server. Findet er keine, kommt nichts dazu.',
    'Really only similar tracks from the server. If it finds none, nothing is added.',
  );
  String get autoplayNoSimilarServer => t(
    'Dieser Server liefert keine ähnlichen Titel – „Ähnlich“ nimmt dann gleiches Genre, gleichen Künstler oder Zufall.',
    'This server has no similar tracks – “Similar” then uses same genre, same artist or random.',
  );

  // ---- Auf anderem Gerät weiterhören ----
  String get playSyncSetting => t('Auf anderen Geräten weiterhören', 'Continue on other devices');
  String get playSyncHint => t(
    'Speichert Warteschlange und Position am Server (bei Pause, Titelwechsel und Verlassen). Beim Öffnen fragt die App, ob du den neueren Stand eines anderen Geräts übernehmen willst.',
    'Saves queue and position on the server (on pause, track change and exit). When opening, the app asks whether to take over a newer state from another device.',
  );
  String get playSyncUnsupported => t(
    'Von diesem Server nicht unterstützt (nur Subsonic-Server wie Navidrome können die Warteschlange speichern).',
    'Not supported by this server (only Subsonic servers such as Navidrome can store the queue).',
  );
  String get playSyncTitle => t('Auf anderem Gerät weiterhören?', 'Continue from another device?');
  String playSyncFrom(String device) => device.isEmpty
      ? t('Auf einem anderen Gerät', 'On another device')
      : t('Auf „$device“', 'On “$device”');
  String playSyncBody(String where, String track, String position, int count) => t(
    '$where lief zuletzt „$track“ bei $position ($count Titel in der Warteschlange). Hier weitermachen? Deine aktuelle Warteschlange wird dabei ersetzt.',
    '$where you last played “$track” at $position ($count tracks in the queue). Continue here? Your current queue will be replaced.',
  );
  String get playSyncAccept => t('Weiterhören', 'Continue');
  String get playSyncDecline => t('Nein, danke', 'No, thanks');
  String get playSyncAdopted => t('Übernommen – zum Abspielen auf Play tippen', 'Taken over – tap play to listen');
}
