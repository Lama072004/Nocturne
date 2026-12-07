import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/wrapped_l10n.dart';
import '../../src/rust/api/wrapped.dart' as rust;
import '../../wrapped/wrapped_logic.dart';
import '../widgets/wrapped_cards.dart';

/// Jahresrückblick „Dein Jahr in Klang“ als Vollbild-Geschichte.
///
/// Bedienung (wie man es von „Stories“ kennt, aber eigene Gestaltung):
///  - rechts tippen: nächste Karte, links tippen (vorderes Drittel): zurück
///  - halten: anhalten, loslassen: weiter
///  - oben: Fortschrittsbalken je Karte, Jahresauswahl, Schließen
///
/// Karten mit Bedienung (Quiz, Top 100, Teilen) laufen nicht von selbst
/// weiter – dort soll niemand mitten im Tippen weitergeschoben werden.
///
/// AKKU: Es gibt genau EINEN AnimationController (den der aktuellen Karte).
/// Er steht still, wenn die Karte fertig ist, wenn der Finger hält, wenn die
/// App in den Hintergrund geht oder eine andere Seite darüber liegt
/// (TickerMode). Keine Timer, nichts läuft im Hintergrund weiter.
class WrappedScreen extends StatefulWidget {
  const WrappedScreen({super.key, this.year});

  /// `null` = laufendes Jahr.
  final int? year;

  /// Öffnet den Rückblick über allem (auch über Tab-Leiste und Mini-Player).
  static Future<void> open(BuildContext context, {int? year}) => Navigator.of(context, rootNavigator: true).push(
    MaterialPageRoute(fullscreenDialog: true, builder: (_) => WrappedScreen(year: year)),
  );

  @override
  State<WrappedScreen> createState() => _WrappedScreenState();
}

class _WrappedScreenState extends State<WrappedScreen> {
  /// Zeitzone des Geräts samt Sommerzeit-Wechseln (siehe wrapped_logic.dart).
  /// Einmal beim Öffnen ermittelt.
  final List<rust.TzOffset> _tz = deviceTzOffsets();

  late int _year = widget.year ?? DateTime.now().year;
  late Future<List<int>> _years = _loadYears();
  late Future<rust.YearInSound> _data = rust.yearInSound(year: _year, tz: _tz);

  /// Neuer Wert = Story beginnt von vorn (anderes Jahr, neue Testdaten).
  int _generation = 0;

  Future<List<int>> _loadYears() async => (await rust.yearInSoundYears(tz: _tz)).toList();

  void _selectYear(int year) => setState(() {
    _year = year;
    _data = rust.yearInSound(year: year, tz: _tz);
    _generation++;
  });

  /// Debug-Werkzeug: Testverlauf erzeugen bzw. entfernen, dann neu laden.
  Future<void> _debug({required bool seed}) async {
    final l = L.of(context);
    final messenger = ScaffoldMessenger.of(context);
    try {
      final n = seed
          ? await rust.debugSeedYearInSound(months: 14, tz: _tz)
          : await rust.debugClearYearInSound();
      messenger.showSnackBar(SnackBar(content: Text(l.yisDebugDone(n))));
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text('$e')));
    }
    // Vor der mounted-Prüfung: Die Startseite muss es auch erfahren, wenn der
    // Rückblick inzwischen geschlossen wurde.
    AppState.instance.historyChanged.value++;
    if (!mounted) return;
    setState(() {
      _years = _loadYears();
      _data = rust.yearInSound(year: _year, tz: _tz);
      _generation++;
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final brightness = Theme.of(context).brightness;
    final loadingPalette = YisPalette.of(YisCard.intro, brightness);
    return Scaffold(
      backgroundColor: loadingPalette.a,
      body: FutureBuilder<rust.YearInSound>(
        future: _data,
        builder: (context, snap) {
          final data = snap.data;
          if (snap.connectionState != ConnectionState.done) {
            return Center(child: CircularProgressIndicator(color: loadingPalette.accent));
          }
          if (data == null) {
            return _Message(
              palette: loadingPalette,
              text: l.yisLoadError,
              detail: '${snap.error}',
              onClose: () => Navigator.of(context).pop(),
            );
          }
          return _StoryPlayer(
            key: ValueKey('$_year/$_generation'),
            data: data,
            topBarExtras: (palette) => [
              FutureBuilder<List<int>>(
                future: _years,
                builder: (context, ys) => _YearButton(
                  palette: palette,
                  year: _year,
                  years: ys.data ?? [_year],
                  onSelected: _selectYear,
                ),
              ),
              const Spacer(),
              // Nur im Debug-Build: Testdaten fürs Ansehen im Emulator.
              if (kDebugMode)
                PopupMenuButton<bool>(
                  icon: Icon(Icons.bug_report_outlined, color: palette.fg),
                  onSelected: (seed) => _debug(seed: seed),
                  itemBuilder: (_) => [
                    PopupMenuItem(value: true, child: Text(l.yisDebugSeed)),
                    PopupMenuItem(value: false, child: Text(l.yisDebugClear)),
                  ],
                ),
              IconButton(
                tooltip: l.yisClose,
                icon: Icon(Icons.close, color: palette.fg),
                onPressed: () => Navigator.of(context).pop(),
              ),
            ],
          );
        },
      ),
    );
  }
}

/// Fehleranzeige im Stil der Karten.
class _Message extends StatelessWidget {
  const _Message({required this.palette, required this.text, this.detail, required this.onClose});

  final YisPalette palette;
  final String text;
  final String? detail;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) => SafeArea(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Align(
            alignment: Alignment.topRight,
            child: IconButton(icon: Icon(Icons.close, color: palette.fg), onPressed: onClose),
          ),
          const Spacer(),
          Text(text, style: TextStyle(color: palette.fg, fontSize: 22, fontWeight: FontWeight.w700)),
          if (detail != null) Text(detail!, style: TextStyle(color: palette.fg.withValues(alpha: 0.7))),
          const Spacer(),
        ],
      ),
    ),
  );
}

/// Jahresauswahl oben links (frühere Jahre bleiben abrufbar).
class _YearButton extends StatelessWidget {
  const _YearButton({required this.palette, required this.year, required this.years, required this.onSelected});

  final YisPalette palette;
  final int year;
  final List<int> years;
  final ValueChanged<int> onSelected;

  @override
  Widget build(BuildContext context) => PopupMenuButton<int>(
    tooltip: L.of(context).yisChooseYear,
    initialValue: year,
    onSelected: onSelected,
    itemBuilder: (_) => [for (final y in years) PopupMenuItem(value: y, child: Text('$y'))],
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text('$year', style: TextStyle(color: palette.fg, fontSize: 16, fontWeight: FontWeight.w700)),
          Icon(Icons.expand_more, color: palette.fg),
        ],
      ),
    ),
  );
}

/// Spielt die Karten nacheinander ab.
class _StoryPlayer extends StatefulWidget {
  const _StoryPlayer({super.key, required this.data, required this.topBarExtras});

  final rust.YearInSound data;

  /// Knöpfe der oberen Leiste, eingefärbt passend zur aktuellen Karte.
  final List<Widget> Function(YisPalette palette) topBarExtras;

  @override
  State<_StoryPlayer> createState() => _StoryPlayerState();
}

class _StoryPlayerState extends State<_StoryPlayer> with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  /// Einblende-Zeit für Karten, die nicht von selbst weiterlaufen.
  static const _interactiveIntro = Duration(milliseconds: 1600);

  late final List<YisCard> _cards = cardsFor(widget.data);
  late final AnimationController _c = AnimationController(vsync: this)..addStatusListener(_onStatus);
  final _summaryKey = GlobalKey();
  int _index = 0;
  bool _holding = false;
  bool _foreground = true;

  YisCard get _card => _cards[_index];
  Duration get _total => cardDuration(_card) ?? _interactiveIntro;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _start();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _c.dispose();
    super.dispose();
  }

  /// App im Hintergrund (oder Teilen-Menü offen): anhalten. Sonst würde
  /// beim Zurückkommen die Zeit „nachgeholt“ und Karten übersprungen.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _foreground = state == AppLifecycleState.resumed;
    _resumeOrPause();
  }

  void _resumeOrPause() {
    if (_foreground && !_holding) {
      if (!_c.isCompleted) _c.forward();
    } else {
      _c.stop();
    }
  }

  void _start() {
    _c.duration = _total;
    _c.value = 0;
    _resumeOrPause();
  }

  void _onStatus(AnimationStatus s) {
    // Nur Karten mit fester Dauer laufen von selbst weiter; die letzte bleibt.
    if (s == AnimationStatus.completed && cardDuration(_card) != null) _go(1);
  }

  void _go(int delta) {
    final next = _index + delta;
    if (next < 0 || next >= _cards.length) {
      // Vor der ersten Karte: diese von vorn. Nach der letzten: stehen bleiben.
      if (next < 0) _start();
      return;
    }
    setState(() => _index = next);
    _start();
  }

  void _onTapUp(TapUpDetails d) {
    final width = context.size?.width ?? 1;
    _go(d.localPosition.dx < width / 3 ? -1 : 1);
  }

  void _hold(bool on) {
    _holding = on;
    _resumeOrPause();
  }

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final brightness = Theme.of(context).brightness;
    final palette = YisPalette.of(_card, brightness);
    final ctx = YisCtx(
      r: widget.data,
      l: l,
      p: palette,
      t: _c,
      total: _total,
      reduceMotion: MediaQuery.disableAnimationsOf(context),
    );
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: palette.isDark ? SystemUiOverlayStyle.light : SystemUiOverlayStyle.dark,
      child: Stack(
        fit: StackFit.expand,
        children: [
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapUp: _onTapUp,
            onLongPressStart: (_) => _hold(true),
            onLongPressEnd: (_) => _hold(false),
            onLongPressCancel: () => _hold(false),
            child: KeyedSubtree(
              // Eigener Schlüssel je Karte: Einblendungen beginnen neu, und
              // der Zustand (z. B. Quiz-Antwort) gehört zur Karte.
              key: ValueKey(_card),
              child: Semantics(
                // Bildschirmleser: Karte als Ganzes vorlesen; Weiterblättern
                // über die Tipp-Aktion.
                onTap: () => _go(1),
                child: buildYisCard(_card, ctx, summaryKey: _summaryKey),
              ),
            ),
          ),
          SafeArea(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(12, 8, 4, 0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  _ProgressBars(count: _cards.length, index: _index, progress: _c, palette: palette),
                  const SizedBox(height: 4),
                  Row(children: widget.topBarExtras(palette)),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Ein dünner Balken je Karte: fertige voll, aktuelle läuft mit, kommende leer.
class _ProgressBars extends StatelessWidget {
  const _ProgressBars({required this.count, required this.index, required this.progress, required this.palette});

  final int count;
  final int index;
  final Animation<double> progress;
  final YisPalette palette;

  @override
  Widget build(BuildContext context) => SizedBox(
    height: 3,
    child: AnimatedBuilder(
      animation: progress,
      builder: (_, _) => Row(
        children: [
          for (var i = 0; i < count; i++)
            Expanded(
              child: Container(
                margin: const EdgeInsets.symmetric(horizontal: 2),
                decoration: BoxDecoration(
                  color: palette.fg.withValues(alpha: 0.25),
                  borderRadius: BorderRadius.circular(2),
                ),
                alignment: Alignment.centerLeft,
                child: FractionallySizedBox(
                  widthFactor: i < index ? 1 : (i == index ? progress.value : 0),
                  child: Container(
                    decoration: BoxDecoration(
                      color: palette.fg,
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                ),
              ),
            ),
        ],
      ),
    ),
  );
}
