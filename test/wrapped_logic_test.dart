import 'dart:math';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:musicplayer/src/rust/api/models.dart';
import 'package:musicplayer/src/rust/api/wrapped.dart';
import 'package:musicplayer/wrapped/wrapped_logic.dart';

/// Tests der Dart-Seite des Jahresrückblicks (ohne Rust: Die erzeugten
/// Datenklassen lassen sich in Tests einfach anlegen).
///
/// Die eigentliche Rechnung ist in Rust getestet (`core::wrapped`); hier
/// geht es um das, was die Oberfläche selbst entscheidet.
void main() {
  group('Zeitzone', () {
    test('fester Versatz: genau ein Eintrag', () {
      final tz = tzOffsetsBetween(
        DateTime.utc(2026),
        DateTime.utc(2026, 12, 31),
        offsetAt: (_) => const Duration(minutes: 60),
      );
      expect(tz, hasLength(1));
      expect(tz.first.offsetMinutes, 60);
      expect(tz.first.fromUtc, DateTime.utc(2026).millisecondsSinceEpoch ~/ 1000);
    });

    test('Sommerzeit: Wechsel auf die Minute genau', () {
      // Mitteleuropa 2026: +2 h ab 29.3. 01:00 UTC, +1 h ab 25.10. 01:00 UTC.
      final summerStart = DateTime.utc(2026, 3, 29, 1);
      final summerEnd = DateTime.utc(2026, 10, 25, 1);
      Duration berlin(DateTime utc) =>
          !utc.isBefore(summerStart) && utc.isBefore(summerEnd)
              ? const Duration(hours: 2)
              : const Duration(hours: 1);
      final tz = tzOffsetsBetween(DateTime.utc(2026), DateTime.utc(2027), offsetAt: berlin);
      expect([for (final o in tz) o.offsetMinutes], [60, 120, 60]);
      int secs(DateTime d) => d.millisecondsSinceEpoch ~/ 1000;
      // Höchstens eine Minute nach dem echten Wechsel.
      expect(tz[1].fromUtc - secs(summerStart), inInclusiveRange(0, 60));
      expect(tz[2].fromUtc - secs(summerEnd), inInclusiveRange(0, 60));
    });

    test('Geräte-Zeitzone deckt 15 Jahre ab', () {
      final tz = deviceTzOffsets(DateTime(2026, 12, 6));
      expect(tz.first.fromUtc, DateTime.utc(2011).millisecondsSinceEpoch ~/ 1000);
    });
  });

  test('Startseiten-Karte erst ab 15. Dezember', () {
    expect(showYearInSoundTeaser(DateTime(2026, 12, 14, 23, 59)), isFalse);
    expect(showYearInSoundTeaser(DateTime(2026, 12, 15)), isTrue);
    expect(showYearInSoundTeaser(DateTime(2026, 12, 31, 23)), isTrue);
    expect(showYearInSoundTeaser(DateTime(2027, 1, 1)), isFalse);
    expect(showYearInSoundTeaser(DateTime(2026, 6, 20)), isFalse);
  });

  test('Hörzeit als min bzw. h/min', () {
    expect(formatHoursMinutes(59), '0 min');
    expect(formatHoursMinutes(59 * 60), '59 min');
    expect(formatHoursMinutes(60 * 60), '1 h 0 min');
    expect(formatHoursMinutes(3 * 3600 + 25 * 60 + 30), '3 h 25 min');
  });

  test('Tausender-Trennzeichen', () {
    expect(groupDigits(0, german: true), '0');
    expect(groupDigits(999, german: true), '999');
    expect(groupDigits(1000, german: true), '1.000');
    expect(groupDigits(1234567, german: false), '1,234,567');
    expect(groupDigits(-12345, german: true), '-12.345');
  });

  group('Quiz', () {
    WrappedTrack wt(String id) =>
        WrappedTrack(track: Track(id: id, title: id, starred: false), plays: 1, secs: BigInt.one);

    test('richtiger Titel immer dabei, höchstens 4 Antworten aus den Top 10', () {
      final top = [for (var i = 0; i < 50; i++) wt('$i')];
      for (var seed = 0; seed < 20; seed++) {
        final o = quizOptions(top, Random(seed));
        expect(o, hasLength(4));
        expect(o.map((t) => t.track.id), contains('0'));
        expect(o.map((t) => t.track.id).toSet(), hasLength(4)); // keine Doppelten
        expect(o.every((t) => int.parse(t.track.id) < 10), isTrue);
      }
    });

    test('mit zwei Titeln zwei Antworten, mit einem kein Quiz', () {
      expect(quizOptions([wt('a'), wt('b')], Random(1)), hasLength(2));
      expect(quizOptions([wt('a')], Random(1)), isEmpty);
    });
  });

  group('Kartenfolge', () {
    YearInSound result({
      bool enough = true,
      int tracks = 10,
      RadioSummary? radio,
      int newArtists = 0,
    }) => YearInSound(
      year: 2026,
      periodStart: 0,
      periodEnd: 1,
      periodLastDay: '2026-12-06',
      periodDays: 340,
      isFinal: false,
      generatedAt: 0,
      enoughData: enough,
      minPlays: 25,
      minDays: 3,
      totalPlays: enough ? 100 : 3,
      totalSecs: BigInt.from(6000),
      listeningDays: enough ? 30 : 1,
      distinctTracks: tracks,
      distinctArtists: 3,
      topDay: DayStat(day: '2026-03-01', plays: 3, secs: BigInt.zero),
      topMonth: null,
      months: const [],
      hours: Uint32List(24),
      topTracks: [
        for (var i = 0; i < tracks; i++)
          WrappedTrack(track: Track(id: '$i', title: '$i', starred: false), plays: 1, secs: BigInt.one),
      ],
      topArtists: const [],
      topAlbums: const [],
      topGenres: const [],
      monthlyArtists: const [],
      newArtistsCount: newArtists,
      newArtists: const [],
      historyBefore: true,
      longestStreak: null,
      listeningAge: null,
      listener: null,
      radio: radio,
    );

    final radio = RadioSummary(
      topStationId: 's',
      topStationName: 'S',
      topStationSecs: BigInt.from(60),
      totalSecs: BigInt.from(60),
      stations: 1,
    );

    test('zu wenig Daten: nur Einstieg und ehrlicher Hinweis', () {
      expect(cardsFor(result(enough: false)), [YisCard.intro, YisCard.tooLittle]);
      // Radio braucht keine Titel-Mindestmenge.
      expect(
        cardsFor(result(enough: false, radio: radio)),
        [YisCard.intro, YisCard.tooLittle, YisCard.radio],
      );
    });

    test('Radio-Karte nur, wenn Radio gehört wurde', () {
      expect(cardsFor(result()), isNot(contains(YisCard.radio)));
      expect(cardsFor(result(radio: radio)), contains(YisCard.radio));
    });

    test('Quiz ab zwei Titeln, Zusammenfassung immer am Ende', () {
      final cards = cardsFor(result(tracks: 1));
      expect(cards, isNot(contains(YisCard.quiz)));
      expect(cards.last, YisCard.summary);
      expect(cardsFor(result()).indexOf(YisCard.quiz), lessThan(cardsFor(result()).indexOf(YisCard.topSong)));
      expect(cardsFor(result(newArtists: 2)), contains(YisCard.newArtists));
    });

    test('Karten mit Bedienung laufen nicht von selbst weiter', () {
      expect(cardDuration(YisCard.quiz), isNull);
      expect(cardDuration(YisCard.top100), isNull);
      expect(cardDuration(YisCard.summary), isNull);
      expect(cardDuration(YisCard.minutes), isNotNull);
    });
  });
}
