import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../l10n.dart';
import '../../l10n/insights_l10n.dart';
import '../../src/rust/api/local.dart';
import '../../src/rust/api/smart.dart' as smart;
import '../actions.dart';

/// Wachstum der Bibliothek (Roadmap Punkt 6): wie viele Titel, Alben oder
/// Künstler es zu jedem Zeitpunkt gab – im letzten Jahr oder insgesamt.
///
/// Quelle ist das Hinzugefügt-Datum des SERVERS in der lokalen Bibliotheks-
/// kopie (Rust rechnet die Kurve, `library_growth`). Gezeichnet wird mit
/// einem eigenen [CustomPainter] statt einer Diagramm-Bibliothek: Eine Linie
/// mit Fläche braucht keine weitere Abhängigkeit.
///
/// AKKU/LEISTUNG: Das Widget steht in einem zugeklappten Abschnitt der
/// Einstellungen. Flutter baut den Inhalt erst beim Aufklappen auf – erst
/// dann läuft [initState] und damit die Rechnung.
class LibraryGrowthChart extends StatefulWidget {
  const LibraryGrowthChart({super.key});

  @override
  State<LibraryGrowthChart> createState() => _LibraryGrowthChartState();
}

class _LibraryGrowthChartState extends State<LibraryGrowthChart> {
  GrowthKind _kind = GrowthKind.tracks;
  GrowthRange _range = GrowthRange.year;
  late Future<GrowthSeries> _series;
  bool _syncing = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  void _load() {
    _series = libraryGrowth(kind: _kind, range: _range);
  }

  Future<void> _sync() async {
    setState(() => _syncing = true);
    try {
      final n = await smart.syncLibrary();
      if (mounted) showToast(context, L.of(context).librarySynced(n));
    } catch (_) {
      if (mounted) showToast(context, L.of(context).t('Abgleich fehlgeschlagen', 'Sync failed'));
    } finally {
      if (mounted) {
        setState(() {
          _syncing = false;
          _load();
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SegmentedButton<GrowthKind>(
            segments: [
              ButtonSegment(value: GrowthKind.tracks, label: Text(l.growthTracks)),
              ButtonSegment(value: GrowthKind.albums, label: Text(l.growthAlbums)),
              ButtonSegment(value: GrowthKind.artists, label: Text(l.growthArtists)),
            ],
            selected: {_kind},
            showSelectedIcon: false,
            onSelectionChanged: (v) => setState(() {
              _kind = v.first;
              _load();
            }),
          ),
          const SizedBox(height: 8),
          SegmentedButton<GrowthRange>(
            segments: [
              ButtonSegment(value: GrowthRange.year, label: Text(l.growthYear)),
              ButtonSegment(value: GrowthRange.all, label: Text(l.growthAll)),
            ],
            selected: {_range},
            showSelectedIcon: false,
            onSelectionChanged: (v) => setState(() {
              _range = v.first;
              _load();
            }),
          ),
          const SizedBox(height: 16),
          FutureBuilder<GrowthSeries>(
            future: _series,
            builder: (context, snap) {
              if (snap.connectionState != ConnectionState.done) {
                return const SizedBox(
                  height: 180,
                  child: Center(child: CircularProgressIndicator()),
                );
              }
              final s = snap.data;
              if (s == null || s.points.length < 2) {
                return _Empty(
                  text: (s != null && s.total > 0) ? l.growthNoDates : l.growthEmpty,
                  syncing: _syncing,
                  onSync: _sync,
                );
              }
              return _Chart(series: s);
            },
          ),
        ],
      ),
    );
  }
}

/// Beschriftung der Hochachse von oben nach unten: größter und kleinster
/// Wert. Ist der Wert überall gleich, nur EINE Zahl – zweimal dieselbe sähe
/// wie ein Fehler aus.
List<int> growthAxisLabels(List<GrowthPoint> points) {
  if (points.isEmpty) return const [];
  final low = points.map((p) => p.total).reduce(math.min);
  final high = points.map((p) => p.total).reduce(math.max);
  return high == low ? [high] : [high, low];
}

/// Leerzustand: noch keine Bibliothekskopie oder der Server liefert kein Datum.
class _Empty extends StatelessWidget {
  const _Empty({required this.text, required this.syncing, required this.onSync});

  final String text;
  final bool syncing;
  final VoidCallback onSync;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 16),
      child: Column(
        children: [
          Icon(Icons.insights, size: 40, color: Theme.of(context).colorScheme.outline),
          const SizedBox(height: 8),
          Text(text, textAlign: TextAlign.center),
          const SizedBox(height: 12),
          FilledButton.tonalIcon(
            onPressed: syncing ? null : onSync,
            icon: syncing
                ? const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Icon(Icons.sync),
            label: Text(l.growthSync),
          ),
        ],
      ),
    );
  }
}

class _Chart extends StatelessWidget {
  const _Chart({required this.series});

  final GrowthSeries series;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final theme = Theme.of(context);
    final m = MaterialLocalizations.of(context);
    final first = series.points.first;
    final last = series.points.last;
    DateTime date(GrowthPoint p) => DateTime.fromMillisecondsSinceEpoch(p.atSecs.toInt() * 1000);
    final small = theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant);
    final labels = growthAxisLabels(series.points);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(l.growthNow(series.total), style: theme.textTheme.titleMedium),
        Text(l.growthAdded(last.total - first.total), style: small),
        const SizedBox(height: 12),
        Semantics(
          label: '${l.growthTitle}: ${first.total} – ${last.total}',
          child: SizedBox(
            height: 180,
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                // Achsenbeschriftung: nur oberster und unterster Wert – mehr
                // braucht eine einzelne steigende Linie nicht. Bei nur einem
                // Wert steht er mittig, auf Höhe der flachen Linie.
                Column(
                  mainAxisAlignment: labels.length > 1
                      ? MainAxisAlignment.spaceBetween
                      : MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.end,
                  children: [for (final v in labels) Text('$v', style: small)],
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: CustomPaint(
                    painter: GrowthPainter(
                      points: series.points,
                      line: theme.colorScheme.primary,
                      grid: theme.colorScheme.outlineVariant,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 4),
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: [
            Text(m.formatShortDate(date(first)), style: small),
            Text(m.formatShortDate(date(last)), style: small),
          ],
        ),
        if (series.undated > 0) ...[
          const SizedBox(height: 8),
          Text(l.growthUndated(series.undated), style: small),
        ],
      ],
    );
  }
}

/// Zeichnet die Kurve: Linie in der Akzentfarbe, darunter eine zarte Fläche,
/// dazu drei feine Hilfslinien. Farben kommen aus dem Theme -> passt in Hell
/// und Dunkel ohne eigene Fallunterscheidung.
class GrowthPainter extends CustomPainter {
  GrowthPainter({required this.points, required this.line, required this.grid});

  final List<GrowthPoint> points;
  final Color line;
  final Color grid;

  @override
  void paint(Canvas canvas, Size size) {
    if (points.length < 2 || size.isEmpty) return;
    final grid = Paint()
      ..color = this.grid
      ..strokeWidth = 1;
    for (var i = 0; i <= 2; i++) {
      final y = size.height * i / 2;
      canvas.drawLine(Offset(0, y), Offset(size.width, y), grid);
    }

    final t0 = points.first.atSecs.toDouble();
    final t1 = points.last.atSecs.toDouble();
    final minV = points.map((p) => p.total).reduce(math.min).toDouble();
    final maxV = points.map((p) => p.total).reduce(math.max).toDouble();
    // Flache Kurve (nichts hinzugekommen): Linie in der Mitte statt Teilen durch null.
    final span = maxV - minV;
    Offset at(GrowthPoint p) {
      final x = t1 > t0 ? (p.atSecs.toDouble() - t0) / (t1 - t0) * size.width : 0.0;
      final y = span > 0 ? size.height - (p.total - minV) / span * size.height : size.height / 2;
      return Offset(x, y);
    }

    final path = Path()..moveTo(at(points.first).dx, at(points.first).dy);
    for (final p in points.skip(1)) {
      final o = at(p);
      path.lineTo(o.dx, o.dy);
    }
    final area = Path.from(path)
      ..lineTo(size.width, size.height)
      ..lineTo(0, size.height)
      ..close();
    canvas.drawPath(area, Paint()..color = line.withValues(alpha: 0.15));
    canvas.drawPath(
      path,
      Paint()
        ..color = line
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.5
        ..strokeJoin = StrokeJoin.round
        ..strokeCap = StrokeCap.round,
    );
  }

  @override
  bool shouldRepaint(GrowthPainter old) =>
      old.points != points || old.line != line || old.grid != grid;
}
