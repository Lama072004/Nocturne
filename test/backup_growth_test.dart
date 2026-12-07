// Tests für die Dart-Teile von Roadmap Punkt 6 (Wachstums-Graph) und
// Punkt 7 (Backup-Stand aus dem Android-Kanal).
//
// Die Rechnungen selbst (Kurve, Backup-Inhalt) prüft Rust (`cargo test`);
// hier geht es nur darum, dass die Oberfläche die Daten sauber übernimmt und
// die Zeichnung in Hell und Dunkel ohne Fehler läuft.

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:musicplayer/backup/backup_service.dart';
import 'package:musicplayer/src/rust/api/local.dart';
import 'package:musicplayer/ui/widgets/library_growth_chart.dart';

void main() {
  test('Backup-Stand: leere und vollständige Antwort', () {
    final empty = BackupStatus.fromMap(null);
    expect(empty.hasFolder, isFalse);
    expect(empty.lastOk, isNull);

    final s = BackupStatus.fromMap({
      'folder': 'Documents',
      'hasFolder': true,
      'auto': true,
      'lastOkMs': 1796653805000,
      'lastError': 'no_space',
    });
    expect(s.folder, 'Documents');
    expect(s.auto, isTrue);
    expect(s.lastOk, DateTime.fromMillisecondsSinceEpoch(1796653805000));
    expect(s.lastError, 'no_space');
    // 0 = noch nie gesichert.
    expect(BackupStatus.fromMap({'lastOkMs': 0}).lastOk, isNull);
  });

  test('Wachstums-Achse: konstanter Wert wird nur einmal beschriftet', () {
    GrowthPoint at(int secs, int total) => GrowthPoint(atSecs: secs, total: total);
    expect(growthAxisLabels([at(0, 5), at(100, 5)]), [5]);
    expect(growthAxisLabels([at(0, 2), at(100, 9)]), [9, 2]);
    expect(growthAxisLabels(const []), isEmpty);
  });

  for (final brightness in Brightness.values) {
    testWidgets('Wachstums-Kurve zeichnet ($brightness)', (tester) async {
      final points = [
        for (var i = 0; i < 10; i++) GrowthPoint(atSecs: i * 86400, total: i * i),
      ];
      // Auch eine flache Kurve (nichts hinzugekommen) darf nicht durch null teilen.
      final flat = [
        const GrowthPoint(atSecs: 0, total: 5),
        const GrowthPoint(atSecs: 100, total: 5),
      ];
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(brightness: brightness),
          home: Column(
            children: [
              for (final p in [points, flat])
                SizedBox(
                  width: 300,
                  height: 150,
                  child: CustomPaint(
                    painter: GrowthPainter(points: p, line: Colors.purple, grid: Colors.grey),
                  ),
                ),
            ],
          ),
        ),
      );
      expect(tester.takeException(), isNull);
      final painter = GrowthPainter(points: points, line: Colors.purple, grid: Colors.grey);
      expect(painter.shouldRepaint(GrowthPainter(points: points, line: Colors.purple, grid: Colors.grey)), isFalse);
      expect(painter.shouldRepaint(GrowthPainter(points: flat, line: Colors.purple, grid: Colors.grey)), isTrue);
    });
  }
}
