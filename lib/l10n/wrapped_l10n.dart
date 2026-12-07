import '../l10n.dart';
import '../src/rust/api/wrapped.dart';

/// Texte des Jahresrückblicks „Dein Jahr in Klang“ / „Your Year in Sound“.
///
/// Als Erweiterung von [L] in eigener Datei (wie die anderen Bereiche),
/// damit `l10n.dart` für dieses Thema nicht angefasst werden muss.
///
/// Ton: persönlich und knapp, aber ehrlich. Wo die Daten wenig hergeben
/// (erstes Jahr mit Nocturne, kaum Verlauf), sagen die Texte das offen,
/// statt eine Zahl größer zu machen, als sie ist.
extension WrappedL10n on L {
  String get yisTitle => t('Dein Jahr in Klang', 'Your Year in Sound');
  String yisTitleYear(int year) =>
      t('Dein Jahr in Klang $year', 'Your Year in Sound $year');

  /// Untertitel im Profil/auf der Startseite.
  String yisEntrySubtitle(int year, bool isFinal) => isFinal
      ? t('Dein Rückblick auf $year ist fertig', 'Your $year recap is ready')
      : t('Rückblick $year – Stand heute', '$year recap – so far');
  String get yisTeaserTitle =>
      t('Dein Jahr in Klang ist da', 'Your Year in Sound is here');
  String get yisTeaserAction => t('Jetzt ansehen', 'Take a look');

  // ---- Bedienung ----
  String get yisClose => t('Rückblick schließen', 'Close recap');
  String get yisChooseYear => t('Jahr wählen', 'Choose year');
  String get yisHoldHint => t(
    'Tippen: weiter · links tippen: zurück · halten: anhalten',
    'Tap: next · tap left: back · hold: pause',
  );
  String get yisTapToContinue => t('Tippen zum Weitermachen', 'Tap to continue');
  String get yisLoadError =>
      t('Rückblick konnte nicht geladen werden', 'Could not load your recap');

  // ---- Zeitraum ----
  String yisPeriodFinal(int year) => t(
    '1. Januar bis 15. Dezember $year',
    'January 1 to December 15, $year',
  );
  String yisPeriodSoFar(String lastDay) =>
      t('1. Januar bis $lastDay – Stand heute', 'January 1 to $lastDay – so far');

  // ---- Intro ----
  String get yisIntroLead => t('Das war', 'This was');
  String get yisIntroLine => t(
    'Was du in Nocturne gehört hast – Titel für Titel, Nacht für Nacht.',
    'What you played in Nocturne – track by track, night by night.',
  );

  // ---- Zu wenig Daten ----
  String get yisTooLittleTitle =>
      t('Noch ein leises Jahr', 'A quiet year so far');
  String yisTooLittleBody(int plays, int minPlays, int days, int minDays) => t(
    'Für einen echten Rückblick brauchen wir mindestens $minPlays Titel '
        '(je über 30 Sekunden) an $minDays verschiedenen Tagen. '
        'Bisher sind es $plays Titel an $days ${days == 1 ? 'Tag' : 'Tagen'}.',
    'For a real recap we need at least $minPlays tracks '
        '(over 30 seconds each) on $minDays different days. '
        'So far it is $plays ${plays == 1 ? 'track' : 'tracks'} on '
        '$days ${days == 1 ? 'day' : 'days'}.',
  );
  String get yisTooLittleHint => t(
    'Hör einfach weiter – der Rückblick wächst mit.',
    'Just keep listening – your recap grows with you.',
  );

  // ---- Minuten ----
  String get yisMinutesLead => t('Du hast zugehört', 'You listened for');
  String get yisMinutesUnit => t('Minuten', 'minutes');
  String yisMinutesDetail(String plays, int days) => t(
    '$plays Titel an $days ${days == 1 ? 'Tag' : 'Tagen'}',
    '$plays tracks on $days ${days == 1 ? 'day' : 'days'}',
  );

  // ---- Stärkster Tag / Monat ----
  String get yisPeakTitle => t('Deine lautesten Zeiten', 'Your loudest times');
  String get yisPeakDay => t('Stärkster Tag', 'Biggest day');
  String get yisPeakMonth => t('Stärkster Monat', 'Biggest month');

  // ---- Quiz ----
  String get yisQuizTitle =>
      t('Was war dein Top-Song?', 'What was your top song?');
  String get yisQuizHint => t('Rate mal!', 'Take a guess!');
  String get yisQuizRight => t('Richtig!', 'Spot on!');
  String yisQuizWrong(String title) =>
      t('Knapp daneben – es war „$title“.', 'Close – it was “$title”.');

  // ---- Titel / Künstler / Alben / Genres ----
  String get yisTopSongLead => t('Dein Song des Jahres', 'Your song of the year');
  String get yisTopTracks => t('Deine Top 5 Titel', 'Your top 5 tracks');
  String get yisTopArtistLead => t('Ganz vorne', 'Out in front');
  String get yisTopArtists => t('Deine Top-Künstler', 'Your top artists');
  String get yisTopAlbums => t('Deine Top-Alben', 'Your top albums');
  String get yisTopGenres => t('Deine Genres', 'Your genres');
  String yisPlays(int n) => t('$n×', '$n×');

  // ---- Monat für Monat ----
  String get yisMonthlyTitle =>
      t('Monat für Monat', 'Month by month');
  String get yisMonthlyHint => t(
    'Wer dich wann begleitet hat',
    'Who kept you company, and when',
  );

  // ---- Neu entdeckt ----
  String get yisNewTitle => t('Neu entdeckt', 'Newly discovered');
  String yisNewCount(int n, bool historyBefore) => historyBefore
      ? t(
          '$n Künstler zum ersten Mal gehört',
          '$n ${n == 1 ? 'artist' : 'artists'} heard for the first time',
        )
      : t(
          '$n Künstler zum ersten Mal in Nocturne',
          '$n ${n == 1 ? 'artist' : 'artists'} for the first time in Nocturne',
        );
  String get yisNewFirstYearHint => t(
    'Dein erstes Jahr mit Nocturne – deshalb ist hier alles neu.',
    'Your first year with Nocturne – so everything counts as new.',
  );

  // ---- Serie ----
  String get yisStreakTitle => t('Deine längste Serie', 'Your longest streak');
  String yisStreakDays(int n) => t('$n Tage am Stück', '$n days in a row');
  String yisStreakRange(String from, String to) =>
      t('vom $from bis $to', 'from $from to $to');

  // ---- Hör-Alter ----
  String get yisAgeTitle => t('Dein Hör-Alter', 'Your listening age');
  String yisAgeBody(int medianYear, int decade) => t(
    'Deine Musik stammt im Mittel aus $medianYear, am liebsten hörst du '
        'die ${_decadeName(decade)}. So klingt jemand, der damit groß wurde.',
    'Your music dates from $medianYear on average, and the '
        '${_decadeName(decade)} are your favourite decade. That is how someone '
        'sounds who grew up with it.',
  );
  String get yisAgeRule => t(
    'Mittleres Erscheinungsjahr deiner Titel, gerechnet ab einem Alter von 20.',
    'Median release year of your tracks, counted from age 20.',
  );
  /// Deutsch „90er“, aber „2000er“/„2010er“ (so spricht man es); Englisch
  /// „1990s“.
  String _decadeName(int decade) =>
      de ? '${decade >= 1910 && decade < 2000 ? decade % 100 : decade}er' : '${decade}s';

  // ---- Hörertyp ----
  String get yisTypeLead => t('Du bist', 'You are');
  String yisTypeName(ListenerKind k) => switch (k) {
    ListenerKind.nightOwl => t('Nachteule', 'Night owl'),
    ListenerKind.albumListener => t('Album-Mensch', 'Album person'),
    ListenerKind.explorer => t('Entdecker', 'Explorer'),
    ListenerKind.repeater => t('Wiederholer', 'Repeater'),
    ListenerKind.allRounder => t('Allrounder', 'All-rounder'),
  };
  String yisTypeReason(ListenerProfile p) {
    final night = (p.nightShare * 100).round();
    final album = (p.albumShare * 100).round();
    final unique = (p.uniqueShare * 100).round();
    final perTrack = p.playsPerTrack.toStringAsFixed(1);
    final perTrackDe = perTrack.replaceAll('.', ',');
    return switch (p.kind) {
      ListenerKind.nightOwl => t(
        '$night % deiner Titel liefen zwischen 22 und 5 Uhr.',
        '$night% of your tracks played between 10 pm and 5 am.',
      ),
      ListenerKind.albumListener => t(
        '$album % deiner Titel hörtest du als ganze Alben am Stück.',
        '$album% of your tracks were whole albums, start to finish.',
      ),
      ListenerKind.explorer => t(
        '$unique % deiner Wiedergaben waren verschiedene Titel.',
        '$unique% of your plays were different tracks.',
      ),
      ListenerKind.repeater => t(
        'Im Schnitt lief jeder Titel $perTrackDe-mal.',
        'On average, each track played $perTrack times.',
      ),
      ListenerKind.allRounder => t(
        'Von allem etwas: kein Muster überwiegt.',
        'A bit of everything: no single pattern wins.',
      ),
    };
  }

  // ---- Radio ----
  String get yisRadioTitle => t('Dein meistgehörter Sender', 'Your top station');
  String yisRadioTotal(String time, int stations) => t(
    'Radio gesamt: $time auf $stations ${stations == 1 ? 'Sender' : 'Sendern'}',
    'Radio in total: $time on $stations ${stations == 1 ? 'station' : 'stations'}',
  );

  // ---- Top 100 ----
  String get yisTop100Title => t('Deine Top 100', 'Your top 100');
  String yisTop100Body(int n) => n >= 100
      ? t('Die 100 Titel, die dich durchs Jahr getragen haben.',
          'The 100 tracks that carried you through the year.')
      : t('Die $n Titel, die dich durchs Jahr getragen haben.',
          'The $n tracks that carried you through the year.');
  String yisPlaylistName(int year) =>
      t('Mein Jahr in Klang $year', 'My Year in Sound $year');
  String get yisPlay => t('Abspielen', 'Play');
  String get yisSaveToServer =>
      t('Als Playlist auf dem Server speichern', 'Save as playlist on server');
  String yisSaved(String name) => t('„$name“ gespeichert', 'Saved “$name”');
  String get yisSaveOffline => t(
    'Offline – Speichern geht nur mit Verbindung zum Server.',
    'Offline – saving needs a connection to your server.',
  );

  // ---- Zusammenfassung / Teilen ----
  String get yisSummaryTitle => t('Dein Jahr auf einen Blick', 'Your year at a glance');
  String get yisMinutesShort => t('Minuten', 'Minutes');
  String get yisTopArtistShort => t('Top-Künstler', 'Top artist');
  String get yisTopSongShort => t('Top-Song', 'Top song');
  String get yisTopGenreShort => t('Top-Genre', 'Top genre');
  String get yisTypeShort => t('Hörertyp', 'Listener type');
  String get yisShare => t('Als Bild teilen', 'Share as image');
  String yisShareText(int year) => t(
    'Mein Jahr in Klang $year – gehört mit Nocturne',
    'My Year in Sound $year – played with Nocturne',
  );
  String get yisShareFailed =>
      t('Teilen hat nicht geklappt', 'Sharing did not work');

  // ---- Debug ----
  String get yisDebugSeed =>
      t('Testdaten erzeugen (14 Monate)', 'Create test data (14 months)');
  String get yisDebugClear => t('Testdaten entfernen', 'Remove test data');
  String yisDebugDone(int n) => t('$n Einträge', '$n entries');

  // ---- Datum ----
  String monthName(int month) => (de
      ? const [
          'Januar', 'Februar', 'März', 'April', 'Mai', 'Juni', 'Juli', //
          'August', 'September', 'Oktober', 'November', 'Dezember',
        ]
      : const [
          'January', 'February', 'March', 'April', 'May', 'June', 'July', //
          'August', 'September', 'October', 'November', 'December',
        ])[(month - 1).clamp(0, 11)];

  String monthShort(int month) => monthName(month).substring(0, 3);

  /// "2026-03-07" -> "7. März" bzw. "March 7".
  String dayLabel(String isoDay) {
    final parts = isoDay.split('-');
    if (parts.length != 3) return isoDay;
    final m = int.tryParse(parts[1]) ?? 1;
    final d = int.tryParse(parts[2]) ?? 1;
    return de ? '$d. ${monthName(m)}' : '${monthName(m)} $d';
  }
}
