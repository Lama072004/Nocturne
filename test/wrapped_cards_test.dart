import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:musicplayer/l10n.dart';
import 'package:musicplayer/src/rust/api/models.dart';
import 'package:musicplayer/src/rust/api/wrapped.dart';
import 'package:musicplayer/ui/widgets/wrapped_cards.dart';
import 'package:musicplayer/wrapped/wrapped_logic.dart';

/// Baut jede Karte des Jahresrückblicks auf einem kleinen Bildschirm
/// (360 × 640, wie 720 × 1280 bei Faktor 2) in hellem und dunklem Design,
/// auf Deutsch (längere Wörter). Schlägt fehl bei Ausnahmen oder
/// Layout-Überlauf („RenderFlex overflowed“ ist in Tests ein Fehler).
///
/// Ohne Rust: Alle Daten sind von Hand gebaut, Cover-IDs leer (sonst
/// würde das Cover-Widget Rust nach der Adresse fragen). Die Karte
/// „Top 100“ fehlt hier, weil sie den Player-Zustand der App braucht.
void main() {
  WrappedEntry entry(String name, int plays, {String? sub}) => WrappedEntry(
    key: name.toLowerCase(),
    name: name,
    subtitle: sub,
    plays: plays,
    secs: BigInt.from(plays * 200),
  );
  final long = 'Ein ausgesprochen langer Künstlername mit Zusatz (Remastered Deluxe Edition)';
  final r = YearInSound(
    year: 2026,
    periodStart: 0,
    periodEnd: 1,
    periodLastDay: '2026-12-06',
    periodDays: 340,
    isFinal: false,
    generatedAt: 0,
    enoughData: true,
    minPlays: 25,
    minDays: 3,
    totalPlays: 4321,
    totalSecs: BigInt.from(987654),
    listeningDays: 280,
    distinctTracks: 1800,
    distinctArtists: 300,
    topDay: DayStat(day: '2026-03-07', plays: 80, secs: BigInt.from(18000)),
    topMonth: MonthStat(month: 9, plays: 600, secs: BigInt.from(120000)),
    months: [for (var m = 1; m <= 12; m++) MonthStat(month: m, plays: m * 10, secs: BigInt.from(m * 9000))],
    hours: Uint32List(24),
    topTracks: [
      for (var i = 0; i < 100; i++)
        WrappedTrack(
          track: Track(id: '$i', title: i == 0 ? long : 'Titel $i', artist: long, starred: false),
          plays: 100 - i,
          secs: BigInt.from(1000),
        ),
    ],
    topArtists: [for (var i = 0; i < 10; i++) entry(i == 0 ? long : 'Künstler $i', 50 - i)],
    topAlbums: [for (var i = 0; i < 10; i++) entry(i == 0 ? long : 'Album $i', 40 - i, sub: long)],
    topGenres: [for (var i = 0; i < 6; i++) entry('Genre $i', 30 - i)],
    monthlyArtists: [
      for (var m = 1; m <= 12; m++)
        MonthArtists(month: m, artists: [for (var i = 0; i < 5; i++) entry(i == 0 ? long : 'K$i', 9 - i)]),
    ],
    newArtistsCount: 1234,
    newArtists: [for (var i = 0; i < 5; i++) entry(long, 5 - i)],
    historyBefore: false,
    longestStreak: const Streak(days: 123, firstDay: '2026-01-30', lastDay: '2026-06-01'),
    listeningAge: const ListeningAge(age: 51, medianYear: 1995, topDecade: 1990, playsWithYear: 3000),
    listener: const ListenerProfile(
      kind: ListenerKind.albumListener,
      nightShare: 0.1,
      albumShare: 0.62,
      uniqueShare: 0.4,
      playsPerTrack: 2.4,
    ),
    radio: RadioSummary(
      topStationId: 's',
      topStationName: long,
      topStationSecs: BigInt.from(36000),
      totalSecs: BigInt.from(99000),
      stations: 3,
    ),
  );

  for (final brightness in Brightness.values) {
    for (final card in YisCard.values.where((c) => c != YisCard.top100)) {
      testWidgets('Karte ${card.name} (${brightness.name}) passt auf kleinen Bildschirm', (tester) async {
        tester.view.physicalSize = const Size(720, 1280);
        tester.view.devicePixelRatio = 2;
        addTearDown(tester.view.reset);
        final data = card == YisCard.tooLittle
            ? YearInSound(
                year: r.year,
                periodStart: 0,
                periodEnd: 1,
                periodLastDay: r.periodLastDay,
                periodDays: 10,
                isFinal: true,
                generatedAt: 0,
                enoughData: false,
                minPlays: 25,
                minDays: 3,
                totalPlays: 4,
                totalSecs: BigInt.from(800),
                listeningDays: 1,
                distinctTracks: 4,
                distinctArtists: 1,
                months: const [],
                hours: Uint32List(24),
                topTracks: const [],
                topArtists: const [],
                topAlbums: const [],
                topGenres: const [],
                monthlyArtists: const [],
                newArtistsCount: 0,
                newArtists: const [],
                historyBefore: true,
              )
            : r;
        final controller = AnimationController(vsync: tester, value: 1);
        addTearDown(controller.dispose);
        await tester.pumpWidget(
          MaterialApp(
            theme: ThemeData(brightness: brightness),
            home: Scaffold(
              body: Builder(
                builder: (context) => buildYisCard(
                  card,
                  YisCtx(
                    r: data,
                    l: L(true),
                    p: YisPalette.of(card, brightness),
                    t: controller,
                    total: const Duration(seconds: 6),
                    reduceMotion: false,
                  ),
                  summaryKey: GlobalKey(),
                ),
              ),
            ),
          ),
        );
        await tester.pump();
        expect(tester.takeException(), isNull);
      });
    }
  }
}
