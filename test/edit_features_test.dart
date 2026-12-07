import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:musicplayer/library/favorites.dart';
import 'package:musicplayer/library/pins.dart';
import 'package:musicplayer/library/ratings.dart';
import 'package:musicplayer/src/rust/api/edits.dart';
import 'package:musicplayer/src/rust/api/models.dart';
import 'package:musicplayer/src/rust/api/settings.dart';
import 'package:musicplayer/ui/selection.dart';
import 'package:musicplayer/ui/widgets/star_rating.dart';
import 'package:musicplayer/ui/widgets/swipe_row.dart';

/// Tests für Bearbeiten und Ordnen (Roadmap-Punkte 1, 4, 11, 12):
/// Auswahl-Logik, Listen-Helfer fürs Entfernen/Rückgängig/Verschieben,
/// Sterne-Widget, die Wischaktion „Bewerten“ und das Überlagern offline
/// vorgemerkter Änderungen.
///
/// Ohne Rust: Alles hier ist reines Dart. Was Rust aufruft (Senden an den
/// Server, Datenbank), prüfen die Rust-Tests (`cargo test`).
void main() {
  group('TrackSelection', () {
    test('auswählen, alle, abwählen, beenden', () {
      final s = TrackSelection();
      var notified = 0;
      s.addListener(() => notified++);

      expect(s.active, isFalse);
      s.start(2);
      expect(s.active, isTrue);
      expect(s.count, 1);
      expect(s.isSelected(2), isTrue);

      s.toggle(0);
      s.toggle(2); // wieder ab
      expect(s.indices, [0]);

      s.toggleAll(4);
      expect(s.indices, [0, 1, 2, 3]);
      expect(s.allSelected(4), isTrue);
      // Nochmal: alle ab, Modus bleibt an.
      s.toggleAll(4);
      expect(s.count, 0);
      expect(s.active, isTrue);

      s.stop();
      expect(s.active, isFalse);
      expect(notified, greaterThanOrEqualTo(6));
    });

    test('pick liefert Listenreihenfolge und überspringt Ungültiges', () {
      final s = TrackSelection()..start(3);
      s.toggle(0);
      s.toggle(9); // gibt es nicht (mehr)
      expect(s.pick(['a', 'b', 'c', 'd']), ['a', 'd']);
    });

    test('leere Liste gilt nie als "alle ausgewählt"', () {
      final s = TrackSelection()..start();
      expect(s.allSelected(0), isFalse);
    });
  });

  group('Listen-Helfer', () {
    test('Ziel beim Ziehen wird wie in Rust gezählt', () {
      // Nach unten: Flutter meldet die Position VOR dem Herausnehmen.
      expect(reorderTarget(0, 3), 2);
      expect(reorderTarget(3, 0), 0);
      expect(moveItem(['a', 'b', 'c', 'd'], 0, reorderTarget(0, 3)), ['b', 'c', 'a', 'd']);
      expect(moveItem(['a', 'b', 'c', 'd'], 3, 1), ['a', 'd', 'b', 'c']);
    });

    test('Entfernen und Rückgängig stellen die alte Liste wieder her', () {
      // Doppelter Titel: Positionen statt IDs machen den Unterschied.
      final before = ['x', 'y', 'x', 'z'];
      final removed = {2: before[2], 3: before[3]};
      final after = removeIndices(before, removed.keys);
      expect(after, ['x', 'y']);
      expect(restoreIndices(after, removed), before);

      final first = {0: before[0]};
      expect(restoreIndices(removeIndices(before, first.keys), first), before);
    });

    test('gesammelt nach oben und nach unten', () {
      final items = ['a', 'b', 'c', 'd', 'e'];
      expect(moveBlock(items, [3, 1], toTop: true), ['b', 'd', 'a', 'c', 'e']);
      expect(moveBlock(items, [0, 2], toTop: false), ['b', 'd', 'e', 'a', 'c']);
      // Nichts gewählt: unverändert.
      expect(moveBlock(items, const [], toTop: true), items);
    });

    test('Angepinnte zuerst, Rest behält seine Reihenfolge', () {
      final pinned = {'c', 'a'};
      expect(pinnedFirst(['a', 'b', 'c', 'd'], pinned.contains), ['a', 'c', 'b', 'd']);
    });
  });

  group('Offline vorgemerkte Änderungen', () {
    test('Bewertungen und Favoriten werden über den Server-Stand gelegt', () {
      const pending = [
        PendingEdit(action: PendingAction.rating, kind: StarKind.track, itemId: 't1', value: 4),
        PendingEdit(action: PendingAction.star, kind: StarKind.album, itemId: 'a1', value: 1),
        PendingEdit(action: PendingAction.rating, kind: StarKind.artist, itemId: 'r1', value: 0),
      ];
      final ratings = RatingStore()..applyPending(pending);
      expect(ratings.rating(StarKind.track, 't1', 2), 4);
      // Offline entfernte Bewertung bleibt entfernt.
      expect(ratings.rating(StarKind.artist, 'r1', 5), 0);
      // Unberührt: Wert vom Server (außerhalb 0–5 wird begrenzt).
      expect(ratings.rating(StarKind.track, 'other', 9), 5);
      expect(ratings.rating(StarKind.track, 'none', null), 0);

      final favorites = FavoriteStore()..applyPending(pending);
      expect(favorites.isStarred(StarKind.album, 'a1', false), isTrue);
      expect(favorites.isStarred(StarKind.track, 't1', false), isFalse);
    });
  });

  group('StarRating', () {
    Widget wrap(Widget child) => MaterialApp(home: Scaffold(body: Center(child: child)));

    testWidgets('Tippen setzt, erneutes Tippen auf denselben Stern entfernt', (tester) async {
      var value = 3;
      final changes = <int>[];
      await tester.pumpWidget(
        wrap(
          StatefulBuilder(
            builder: (context, setState) => StarRating(
              value: value,
              onChanged: (v) => setState(() {
                changes.add(v);
                value = v;
              }),
            ),
          ),
        ),
      );
      expect(find.byIcon(Icons.star_rounded), findsNWidgets(3));
      expect(find.byIcon(Icons.star_outline_rounded), findsNWidgets(2));

      // Fünfter Stern → 5.
      await tester.tap(find.byType(InkResponse).at(4));
      await tester.pump();
      expect(value, 5);
      expect(find.byIcon(Icons.star_rounded), findsNWidgets(5));

      // Nochmal der fünfte → Bewertung weg.
      await tester.tap(find.byType(InkResponse).at(4));
      await tester.pump();
      expect(value, 0);
      expect(changes, [5, 0]);
      expect(StarRating.nextValue(2, 4), 4);
      expect(StarRating.nextValue(4, 4), 0);
    });

    testWidgets('Ohne onChanged nur Anzeige; Berührungsfläche groß genug', (tester) async {
      await tester.pumpWidget(wrap(const StarRating(value: 2)));
      final size = tester.getSize(find.byType(InkResponse).first);
      // 28 + 12 breit, 28 + 20 hoch: zusammen mit dem Nachbarn ≥ 48 px.
      expect(size.height, greaterThanOrEqualTo(48));
      await tester.tap(find.byType(InkResponse).first);
      await tester.pump();
      expect(find.byIcon(Icons.star_rounded), findsNWidgets(2));
    });
  });

  group('Wischaktion „Bewerten“', () {
    testWidgets('Wischen nach rechts löst „Bewerten“ aus und zeigt es an', (tester) async {
      SwipeAction? fired;
      const actions = SwipeSet(
        rightShort: SwipeAction.rate,
        rightLong: SwipeAction.none,
        leftShort: SwipeAction.togglePin,
        leftLong: SwipeAction.none,
      );
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SwipeRow(
              actions: actions,
              onAction: (a) => fired = a,
              child: const SizedBox(height: 64, width: 400, child: Text('Zeile')),
            ),
          ),
        ),
      );

      final gesture = await tester.startGesture(tester.getCenter(find.text('Zeile')));
      await gesture.moveBy(const Offset(40, 0));
      await gesture.moveBy(const Offset(60, 0));
      await tester.pump();
      // Hintergrund nennt die Aktion (englische Testumgebung) mit Stern.
      expect(find.text('Rate'), findsOneWidget);
      expect(find.byIcon(Icons.star_outline), findsOneWidget);
      await gesture.up();
      await tester.pumpAndSettle();
      expect(fired, SwipeAction.rate);

      // Nach links: Anpinnen.
      final back = await tester.startGesture(tester.getCenter(find.text('Zeile')));
      await back.moveBy(const Offset(-40, 0));
      await back.moveBy(const Offset(-60, 0));
      await tester.pump();
      expect(find.text('Pin'), findsOneWidget);
      await back.up();
      await tester.pumpAndSettle();
      expect(fired, SwipeAction.togglePin);
    });

    test('Jede Wischaktion hat ein eigenes Symbol', () {
      final icons = {for (final a in SwipeAction.values) swipeActionIcon(a)};
      expect(icons.length, SwipeAction.values.length);
    });
  });
}
