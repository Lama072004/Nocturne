import 'dart:math';
import 'dart:ui' show ImageByteFormat;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/wrapped_l10n.dart';
import '../../src/rust/api/library.dart' as rust;
import '../../src/rust/api/models.dart';
import '../../src/rust/api/wrapped.dart';
import '../../wrapped/wrapped_logic.dart';
import 'cover.dart';
import 'logo.dart';

/// Die einzelnen Vollbild-Karten des Jahresrückblicks „Dein Jahr in Klang“.
///
/// GESTALTUNG (bewusst eigene, nicht die von Spotify): Nocturne heißt
/// „Nachtstück“ – jede Karte ist ein Stück Nachthimmel mit eigener Farbe,
/// dünnen Klangringen, die sich langsam ausbreiten, und ein paar Sternen.
/// Schrift links ausgerichtet, ruhig, eine große Zahl oder ein großer Name
/// je Karte. Im hellen Design werden dieselben Farben zu einer
/// Morgendämmerung aufgehellt (dunkle Schrift).
///
/// AKKU: Keine Karte hat einen eigenen Dauer-Animations-Timer. Alles, was
/// sich bewegt (Einblenden, Hochzählen, Ringe), hängt am EINEN
/// Fortschritts-Controller des Story-Players. Der läuft nur, solange die
/// Karte sichtbar ist und die App im Vordergrund steht; danach steht alles.
/// Mit „Animationen entfernen“ (Bedienungshilfen) erscheint alles sofort.

// ---------------------------------------------------------------------------
// Farben
// ---------------------------------------------------------------------------

/// Farben einer Karte: Verlauf von [a] nach [b], Hervorhebung [accent],
/// Schrift [fg].
class YisPalette {
  const YisPalette(this.a, this.b, this.accent, this.fg);

  final Color a;
  final Color b;
  final Color accent;
  final Color fg;

  bool get isDark => ThemeData.estimateBrightnessForColor(a) == Brightness.dark;

  /// Grundfarben (dunkel) je Karte: Nacht-Töne mit je eigener Hervorhebung.
  static const _night = <YisCard, (int, int, int)>{
    YisCard.intro: (0xFF0B1026, 0xFF2B1B5A, 0xFFF5C96A),
    YisCard.tooLittle: (0xFF101826, 0xFF2A3550, 0xFFC9D6FF),
    YisCard.minutes: (0xFF07202F, 0xFF0F5E6B, 0xFF7FF5D6),
    YisCard.peaks: (0xFF240C28, 0xFF6B1E4A, 0xFFFFB4A2),
    YisCard.quiz: (0xFF10142E, 0xFF3A2F7A, 0xFFC9B8FF),
    YisCard.topSong: (0xFF1B0E2E, 0xFF4B1D6B, 0xFFF5C96A),
    YisCard.artists: (0xFF0B1A2A, 0xFF1F4E79, 0xFF9AD1FF),
    YisCard.albums: (0xFF26150B, 0xFF6B3A1D, 0xFFFFD8A8),
    YisCard.genres: (0xFF0A2219, 0xFF1D6B4B, 0xFFB8F5C9),
    YisCard.monthly: (0xFF12122A, 0xFF2D2D5C, 0xFFF5C96A),
    YisCard.newArtists: (0xFF260B17, 0xFF79203F, 0xFFFFC2D4),
    YisCard.streak: (0xFF1A1605, 0xFF5C4A0A, 0xFFFFE08A),
    YisCard.age: (0xFF0A1A2A, 0xFF34506B, 0xFFB6E3FF),
    YisCard.listener: (0xFF160B2E, 0xFF3D1F7A, 0xFFE0C3FF),
    YisCard.radio: (0xFF062A26, 0xFF0E5C52, 0xFFA8FFE8),
    YisCard.top100: (0xFF0B1026, 0xFF1E2A5A, 0xFFF5C96A),
    YisCard.summary: (0xFF0B1026, 0xFF2B1B5A, 0xFFF5C96A),
  };

  factory YisPalette.of(YisCard card, Brightness brightness) {
    final (a, b, accent) = _night[card]!;
    final night = YisPalette(Color(a), Color(b), Color(accent), const Color(0xFFF4F1FF));
    if (brightness == Brightness.dark) return night;
    // Hell: dieselben Farbtöne als „Morgendämmerung“, Schrift dunkel,
    // Hervorhebung abgedunkelt (sonst zu wenig Kontrast auf Hell).
    return YisPalette(
      Color.lerp(night.b, Colors.white, 0.86)!,
      Color.lerp(night.a, Colors.white, 0.72)!,
      Color.lerp(night.accent, Colors.black, 0.55)!,
      const Color(0xFF141826),
    );
  }
}

// ---------------------------------------------------------------------------
// Gemeinsame Bausteine
// ---------------------------------------------------------------------------

/// Alles, was eine Karte zum Bauen braucht.
class YisCtx {
  YisCtx({
    required this.r,
    required this.l,
    required this.p,
    required this.t,
    required this.total,
    required this.reduceMotion,
  });

  final YearInSound r;
  final L l;
  final YisPalette p;

  /// Fortschritt der Karte 0..1 (der Controller des Story-Players).
  final Animation<double> t;

  /// Wie lange [t] von 0 bis 1 braucht.
  final Duration total;
  final bool reduceMotion;

  /// Teilabschnitt von [t] in echter Zeit (ms ab Kartenbeginn), damit
  /// Einblendungen gleich schnell sind – egal wie lange die Karte steht.
  Animation<double> phase(int fromMs, int toMs) {
    if (reduceMotion) return const AlwaysStoppedAnimation(1);
    final ms = max(1, total.inMilliseconds);
    final f = (fromMs / ms).clamp(0.0, 0.999);
    final e = (toMs / ms).clamp(f + 0.001, 1.0);
    return CurvedAnimation(parent: t, curve: Interval(f, e, curve: Curves.easeOutCubic));
  }

  bool get de => l.de;

  TextStyle get overline => TextStyle(
    color: p.accent,
    fontSize: 13,
    fontWeight: FontWeight.w700,
    letterSpacing: 2.2,
  );
  TextStyle get huge => TextStyle(
    color: p.fg,
    fontSize: 64,
    height: 1.0,
    fontWeight: FontWeight.w800,
    letterSpacing: -1.5,
  );
  TextStyle get big => TextStyle(
    color: p.fg,
    fontSize: 34,
    height: 1.1,
    fontWeight: FontWeight.w800,
    letterSpacing: -0.5,
  );
  TextStyle get title => TextStyle(color: p.fg, fontSize: 20, fontWeight: FontWeight.w700);
  TextStyle get body => TextStyle(color: p.fg.withValues(alpha: 0.86), fontSize: 16, height: 1.35);
  TextStyle get small => TextStyle(color: p.fg.withValues(alpha: 0.66), fontSize: 13, height: 1.3);
}

/// Hintergrund und Rahmen jeder Karte: Verlauf, Klangringe, Sterne. Der
/// Inhalt wird bei Bedarf verkleinert (kleine Bildschirme, große Schrift),
/// statt überzulaufen.
class YisFrame extends StatelessWidget {
  const YisFrame({super.key, required this.ctx, required this.child, this.bottom});

  final YisCtx ctx;
  final Widget child;

  /// Unten fest stehende Knöpfe (nicht mitverkleinert).
  final Widget? bottom;

  @override
  Widget build(BuildContext context) {
    final p = ctx.p;
    return DecoratedBox(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [p.a, p.b],
        ),
      ),
      child: Stack(
        fit: StackFit.expand,
        children: [
          // `repaint: t`: Nur die Ringe werden neu gemalt, nicht die Karte.
          CustomPaint(painter: _SkyPainter(ctx.reduceMotion ? null : ctx.t, p.fg)),
          SafeArea(
            child: Padding(
              // Oben Platz für Fortschrittsbalken und Jahresauswahl.
              padding: const EdgeInsets.fromLTRB(24, 84, 24, 24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Expanded(
                    child: LayoutBuilder(
                      builder: (context, c) => Align(
                        alignment: Alignment.topLeft,
                        child: FittedBox(
                          fit: BoxFit.scaleDown,
                          alignment: Alignment.topLeft,
                          child: SizedBox(
                            width: c.maxWidth,
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [child],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  if (bottom != null) ...[const SizedBox(height: 16), bottom!],
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Nachthimmel: feste Sterne und drei Klangringe unten rechts, die sich mit
/// dem Fortschritt der Karte ausbreiten.
class _SkyPainter extends CustomPainter {
  _SkyPainter(this.t, this.color) : super(repaint: t);

  final Animation<double>? t;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    // Sterne: feste Positionen (gleicher Zufall bei jedem Malen).
    final rng = Random(7);
    final star = Paint()..color = color.withValues(alpha: 0.35);
    for (var i = 0; i < 28; i++) {
      final o = Offset(rng.nextDouble() * size.width, rng.nextDouble() * size.height * 0.6);
      canvas.drawCircle(o, rng.nextDouble() * 1.2 + 0.4, star);
    }
    final v = t?.value ?? 1.0;
    final center = Offset(size.width * 0.92, size.height * 0.96);
    final base = size.shortestSide;
    for (var i = 0; i < 3; i++) {
      final r = base * (0.35 + 0.28 * i + 0.12 * v);
      final ring = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.2
        ..color = color.withValues(alpha: 0.10 - 0.025 * i);
      canvas.drawCircle(center, r, ring);
    }
  }

  @override
  bool shouldRepaint(_SkyPainter old) => old.t != t || old.color != color;
}

/// Blendet [child] mit [anim] ein und schiebt es ein Stück nach oben.
class _Reveal extends StatelessWidget {
  const _Reveal({required this.anim, required this.child});

  final Animation<double> anim;
  final Widget child;

  @override
  Widget build(BuildContext context) => FadeTransition(
    opacity: anim,
    child: SlideTransition(
      position: Tween(begin: const Offset(0, 0.25), end: Offset.zero).animate(anim),
      child: child,
    ),
  );
}

/// Kleine Überschrift in Großbuchstaben mit Abstand.
Widget _over(YisCtx ctx, String text) => Padding(
  padding: const EdgeInsets.only(bottom: 12),
  child: Text(text.toUpperCase(), style: ctx.overline),
);

String _minutes(YisCtx ctx, BigInt secs) =>
    groupDigits(secs.toInt() ~/ 60, german: ctx.de);

/// Eine Zeile einer Rangliste: Platz, optional Bild, Name, Zusatz, Anzahl.
class _RankRow extends StatelessWidget {
  const _RankRow({
    required this.ctx,
    required this.rank,
    required this.name,
    this.subtitle,
    this.coverId,
    this.showCover = false,
    required this.plays,
  });

  final YisCtx ctx;
  final int rank;
  final String name;
  final String? subtitle;
  final String? coverId;
  final bool showCover;
  final int plays;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 6),
    child: Row(
      children: [
        SizedBox(
          width: 34,
          child: Text(
            '$rank',
            style: TextStyle(
              color: rank == 1 ? ctx.p.accent : ctx.p.fg.withValues(alpha: 0.6),
              fontSize: 22,
              fontWeight: FontWeight.w800,
            ),
          ),
        ),
        if (showCover) ...[Cover(coverId: coverId, size: 44), const SizedBox(width: 12)],
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(name, maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.title.copyWith(fontSize: 17)),
              if (subtitle != null)
                Text(subtitle!, maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.small),
            ],
          ),
        ),
        const SizedBox(width: 8),
        Text(ctx.l.yisPlays(plays), style: ctx.small),
      ],
    ),
  );
}

// ---------------------------------------------------------------------------
// Karten
// ---------------------------------------------------------------------------

/// Baut die Karte [card]. [summaryKey] markiert das Plakat der
/// Zusammenfassung, das beim Teilen als Bild gespeichert wird.
Widget buildYisCard(YisCard card, YisCtx ctx, {required GlobalKey summaryKey}) => switch (card) {
  YisCard.intro => _IntroCard(ctx),
  YisCard.tooLittle => _TooLittleCard(ctx),
  YisCard.minutes => _MinutesCard(ctx),
  YisCard.peaks => _PeaksCard(ctx),
  YisCard.quiz => _QuizCard(ctx),
  YisCard.topSong => _TopSongCard(ctx),
  YisCard.artists => _ListCard(
    ctx,
    lead: ctx.l.yisTopArtistLead,
    title: ctx.l.yisTopArtists,
    entries: ctx.r.topArtists,
  ),
  YisCard.albums => _ListCard(
    ctx,
    lead: ctx.l.yisTopAlbums,
    title: ctx.l.yisTopAlbums,
    entries: ctx.r.topAlbums,
    covers: true,
  ),
  YisCard.genres => _GenresCard(ctx),
  YisCard.monthly => _MonthlyCard(ctx),
  YisCard.newArtists => _NewArtistsCard(ctx),
  YisCard.streak => _StreakCard(ctx),
  YisCard.age => _AgeCard(ctx),
  YisCard.listener => _ListenerCard(ctx),
  YisCard.radio => _RadioCard(ctx),
  YisCard.top100 => _Top100Card(ctx),
  YisCard.summary => _SummaryCard(ctx, summaryKey),
};

class _IntroCard extends StatelessWidget {
  const _IntroCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final r = ctx.r;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const SizedBox(height: 40),
          _Reveal(anim: ctx.phase(0, 700), child: NocturneLogo(size: 56, color: ctx.p.accent)),
          const SizedBox(height: 28),
          _Reveal(anim: ctx.phase(200, 900), child: Text(l.yisIntroLead, style: ctx.title)),
          _Reveal(
            anim: ctx.phase(350, 1100),
            child: Text(l.yisTitle, style: ctx.big.copyWith(fontSize: 40)),
          ),
          _Reveal(
            anim: ctx.phase(500, 1300),
            child: Text('${r.year}', style: ctx.huge.copyWith(color: ctx.p.accent, fontSize: 96)),
          ),
          const SizedBox(height: 20),
          _Reveal(
            anim: ctx.phase(800, 1600),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(l.yisIntroLine, style: ctx.body),
                const SizedBox(height: 8),
                Text(
                  r.isFinal
                      ? l.yisPeriodFinal(r.year)
                      : l.yisPeriodSoFar(l.dayLabel(r.periodLastDay)),
                  style: ctx.small,
                ),
                const SizedBox(height: 24),
                Text(l.yisHoldHint, style: ctx.small),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _TooLittleCard extends StatelessWidget {
  const _TooLittleCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final r = ctx.r;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: _Reveal(
        anim: ctx.phase(0, 700),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const SizedBox(height: 40),
            Icon(Icons.nights_stay_outlined, color: ctx.p.accent, size: 48),
            const SizedBox(height: 20),
            Text(l.yisTooLittleTitle, style: ctx.big),
            const SizedBox(height: 16),
            Text(
              l.yisTooLittleBody(r.totalPlays, r.minPlays, r.listeningDays, r.minDays),
              style: ctx.body,
            ),
            if (r.totalPlays > 0) ...[
              const SizedBox(height: 16),
              Text('${_minutes(ctx, r.totalSecs)} ${l.yisMinutesUnit}', style: ctx.title),
            ],
            const SizedBox(height: 16),
            Text(l.yisTooLittleHint, style: ctx.small),
          ],
        ),
      ),
    );
  }
}

class _MinutesCard extends StatelessWidget {
  const _MinutesCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final r = ctx.r;
    final l = ctx.l;
    final minutes = r.totalSecs.toInt() ~/ 60;
    final count = ctx.phase(300, 2300);
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const SizedBox(height: 60),
          _Reveal(anim: ctx.phase(0, 700), child: Text(l.yisMinutesLead, style: ctx.title)),
          const SizedBox(height: 8),
          // Hochzählen: nur solange die Karte läuft (hängt am Controller).
          AnimatedBuilder(
            animation: count,
            builder: (_, _) => Text(
              groupDigits((minutes * count.value).round(), german: ctx.de),
              style: ctx.huge.copyWith(color: ctx.p.accent, fontSize: 84),
            ),
          ),
          Text(l.yisMinutesUnit, style: ctx.big),
          const SizedBox(height: 24),
          _Reveal(
            anim: ctx.phase(1600, 2400),
            child: Text(
              l.yisMinutesDetail(groupDigits(r.totalPlays, german: ctx.de), r.listeningDays),
              style: ctx.body,
            ),
          ),
        ],
      ),
    );
  }
}

class _PeaksCard extends StatelessWidget {
  const _PeaksCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final r = ctx.r;
    final l = ctx.l;
    final day = r.topDay!;
    final month = r.topMonth;
    final maxSecs = r.months.fold<int>(1, (m, e) => max(m, e.secs.toInt()));
    final grow = ctx.phase(900, 2200);
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisPeakTitle),
          _Reveal(
            anim: ctx.phase(0, 700),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(l.yisPeakDay, style: ctx.small),
                Text(l.dayLabel(day.day), style: ctx.big),
                Text('${_minutes(ctx, day.secs)} ${l.yisMinutesUnit} · ${l.yisPlays(day.plays)}', style: ctx.body),
              ],
            ),
          ),
          if (month != null) ...[
            const SizedBox(height: 24),
            _Reveal(
              anim: ctx.phase(400, 1100),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(l.yisPeakMonth, style: ctx.small),
                  Text(l.monthName(month.month), style: ctx.big),
                  Text('${_minutes(ctx, month.secs)} ${l.yisMinutesUnit}', style: ctx.body),
                ],
              ),
            ),
          ],
          const SizedBox(height: 28),
          // Zwölf Balken, der stärkste Monat in der Hervorhebungsfarbe.
          SizedBox(
            height: 120,
            child: AnimatedBuilder(
              animation: grow,
              builder: (_, _) => Row(
                crossAxisAlignment: CrossAxisAlignment.end,
                children: [
                  for (final m in r.months)
                    Expanded(
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.end,
                        children: [
                          Container(
                            height: 2 + 92 * grow.value * m.secs.toInt() / maxSecs,
                            margin: const EdgeInsets.symmetric(horizontal: 3),
                            decoration: BoxDecoration(
                              color: m.month == month?.month
                                  ? ctx.p.accent
                                  : ctx.p.fg.withValues(alpha: 0.28),
                              borderRadius: BorderRadius.circular(3),
                            ),
                          ),
                          const SizedBox(height: 6),
                          Text(
                            l.monthShort(m.month).substring(0, 1),
                            style: ctx.small.copyWith(fontSize: 11),
                          ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _QuizCard extends StatefulWidget {
  const _QuizCard(this.ctx);

  final YisCtx ctx;

  @override
  State<_QuizCard> createState() => _QuizCardState();
}

class _QuizCardState extends State<_QuizCard> {
  late final List<WrappedTrack> _options = quizOptions(widget.ctx.r.topTracks, Random());
  String? _picked;

  @override
  Widget build(BuildContext context) {
    final ctx = widget.ctx;
    final l = ctx.l;
    final right = ctx.r.topTracks.first.track;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisQuizHint),
          Text(l.yisQuizTitle, style: ctx.big),
          const SizedBox(height: 24),
          for (final (i, o) in _options.indexed)
            _Reveal(
              anim: ctx.phase(200 + 120 * i, 900 + 120 * i),
              child: Padding(
                padding: const EdgeInsets.only(bottom: 10),
                child: _QuizOption(
                  ctx: ctx,
                  track: o.track,
                  // Nach der Antwort: richtige grün umrandet, falsche Wahl rot.
                  state: _picked == null
                      ? null
                      : o.track.id == right.id
                      ? true
                      : o.track.id == _picked
                      ? false
                      : null,
                  onTap: _picked != null
                      ? null
                      : () {
                          HapticFeedback.selectionClick();
                          setState(() => _picked = o.track.id);
                        },
                ),
              ),
            ),
          if (_picked != null) ...[
            const SizedBox(height: 8),
            Text(
              _picked == right.id ? l.yisQuizRight : l.yisQuizWrong(right.title),
              style: ctx.title.copyWith(color: ctx.p.accent),
            ),
            const SizedBox(height: 4),
            Text(l.yisTapToContinue, style: ctx.small),
          ],
        ],
      ),
    );
  }
}

class _QuizOption extends StatelessWidget {
  const _QuizOption({required this.ctx, required this.track, required this.state, this.onTap});

  final YisCtx ctx;
  final Track track;

  /// `true` = richtige Antwort, `false` = falsch gewählt, `null` = neutral.
  final bool? state;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final border = switch (state) {
      true => const Color(0xFF5BE38C),
      false => const Color(0xFFFF7A7A),
      null => ctx.p.fg.withValues(alpha: 0.25),
    };
    return Material(
      color: ctx.p.fg.withValues(alpha: 0.08),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(color: border, width: state == null ? 1 : 2.5),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(10),
          child: Row(
            children: [
              Cover(coverId: track.coverArtId, size: 44),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(track.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.title.copyWith(fontSize: 16)),
                    if (track.artist != null)
                      Text(track.artist!, maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.small),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _TopSongCard extends StatelessWidget {
  const _TopSongCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final l = ctx.l;
    final top = ctx.r.topTracks;
    final first = top.first;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisTopSongLead),
          _Reveal(
            anim: ctx.phase(0, 800),
            child: Row(
              children: [
                Cover(coverId: first.track.coverArtId, size: 112, radius: 10),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(first.track.title, maxLines: 3, overflow: TextOverflow.ellipsis, style: ctx.big.copyWith(fontSize: 26)),
                      if (first.track.artist != null)
                        Text(first.track.artist!, maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.body),
                      const SizedBox(height: 6),
                      Text(l.yisPlays(first.plays), style: ctx.title.copyWith(color: ctx.p.accent)),
                    ],
                  ),
                ),
              ],
            ),
          ),
          if (top.length > 1) ...[
            const SizedBox(height: 28),
            Text(l.yisTopTracks, style: ctx.small),
            const SizedBox(height: 4),
            for (final (i, e) in top.take(5).indexed.skip(1))
              _Reveal(
                anim: ctx.phase(700 + 150 * i, 1400 + 150 * i),
                child: _RankRow(
                  ctx: ctx,
                  rank: i + 1,
                  name: e.track.title,
                  subtitle: e.track.artist,
                  coverId: e.track.coverArtId,
                  showCover: true,
                  plays: e.plays,
                ),
              ),
          ],
        ],
      ),
    );
  }
}

/// Rangliste für Künstler und Alben (Top 5, Platz 1 groß).
class _ListCard extends StatelessWidget {
  const _ListCard(this.ctx, {required this.lead, required this.title, required this.entries, this.covers = false});

  final YisCtx ctx;
  final String lead;
  final String title;
  final List<WrappedEntry> entries;
  final bool covers;

  @override
  Widget build(BuildContext context) {
    final first = entries.first;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, lead),
          _Reveal(
            anim: ctx.phase(0, 800),
            child: Row(
              children: [
                if (covers) ...[
                  Cover(coverId: first.coverArtId, size: 96, radius: 10),
                  const SizedBox(width: 16),
                ],
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(first.name, maxLines: 3, overflow: TextOverflow.ellipsis, style: ctx.big),
                      if (first.subtitle != null) Text(first.subtitle!, style: ctx.body),
                      Text(
                        '${ctx.l.yisPlays(first.plays)} · ${_minutes(ctx, first.secs)} ${ctx.l.yisMinutesUnit}',
                        style: ctx.body.copyWith(color: ctx.p.accent),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 24),
          Text(title, style: ctx.small),
          const SizedBox(height: 4),
          for (final (i, e) in entries.take(5).indexed.skip(1))
            _Reveal(
              anim: ctx.phase(700 + 150 * i, 1400 + 150 * i),
              child: _RankRow(
                ctx: ctx,
                rank: i + 1,
                name: e.name,
                subtitle: e.subtitle,
                coverId: e.coverArtId,
                showCover: covers,
                plays: e.plays,
              ),
            ),
        ],
      ),
    );
  }
}

/// Genres als waagrechte Balken (Anteil an den Wiedergaben der Top 5).
class _GenresCard extends StatelessWidget {
  const _GenresCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final genres = ctx.r.topGenres.take(5).toList();
    final maxPlays = genres.first.plays;
    final grow = ctx.phase(300, 1800);
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, ctx.l.yisTopGenres),
          _Reveal(anim: ctx.phase(0, 700), child: Text(genres.first.name, style: ctx.big.copyWith(fontSize: 44))),
          const SizedBox(height: 28),
          AnimatedBuilder(
            animation: grow,
            builder: (_, _) => Column(
              children: [
                for (final (i, g) in genres.indexed)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 14),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Expanded(child: Text(g.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.title.copyWith(fontSize: 16))),
                            Text(ctx.l.yisPlays(g.plays), style: ctx.small),
                          ],
                        ),
                        const SizedBox(height: 6),
                        LayoutBuilder(
                          builder: (_, c) => Container(
                            width: max(4, c.maxWidth * grow.value * g.plays / maxPlays),
                            height: 8,
                            decoration: BoxDecoration(
                              color: i == 0 ? ctx.p.accent : ctx.p.fg.withValues(alpha: 0.35),
                              borderRadius: BorderRadius.circular(4),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _MonthlyCard extends StatelessWidget {
  const _MonthlyCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisMonthlyTitle),
          Text(l.yisMonthlyHint, style: ctx.body),
          const SizedBox(height: 16),
          for (final (i, m) in ctx.r.monthlyArtists.indexed)
            _Reveal(
              anim: ctx.phase(200 + 90 * i, 900 + 90 * i),
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.baseline,
                  textBaseline: TextBaseline.alphabetic,
                  children: [
                    SizedBox(
                      width: 46,
                      child: Text(l.monthShort(m.month), style: ctx.small.copyWith(color: ctx.p.accent, fontWeight: FontWeight.w700)),
                    ),
                    Expanded(
                      child: Text.rich(
                        TextSpan(
                          children: [
                            TextSpan(text: m.artists.first.name, style: ctx.title.copyWith(fontSize: 16)),
                            if (m.artists.length > 1)
                              TextSpan(
                                text: '  ${m.artists.skip(1).map((a) => a.name).join(' · ')}',
                                style: ctx.small,
                              ),
                          ],
                        ),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _NewArtistsCard extends StatelessWidget {
  const _NewArtistsCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final r = ctx.r;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisNewTitle),
          _Reveal(
            anim: ctx.phase(0, 800),
            child: Text(groupDigits(r.newArtistsCount, german: ctx.de), style: ctx.huge.copyWith(color: ctx.p.accent)),
          ),
          const SizedBox(height: 4),
          Text(l.yisNewCount(r.newArtistsCount, r.historyBefore), style: ctx.title),
          if (!r.historyBefore) ...[
            const SizedBox(height: 8),
            Text(l.yisNewFirstYearHint, style: ctx.small),
          ],
          const SizedBox(height: 20),
          for (final (i, a) in r.newArtists.indexed)
            _Reveal(
              anim: ctx.phase(700 + 150 * i, 1400 + 150 * i),
              child: _RankRow(ctx: ctx, rank: i + 1, name: a.name, plays: a.plays),
            ),
        ],
      ),
    );
  }
}

class _StreakCard extends StatelessWidget {
  const _StreakCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final s = ctx.r.longestStreak!;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const SizedBox(height: 40),
          _over(ctx, l.yisStreakTitle),
          _Reveal(
            anim: ctx.phase(0, 900),
            child: Text('${s.days}', style: ctx.huge.copyWith(color: ctx.p.accent, fontSize: 110)),
          ),
          Text(l.yisStreakDays(s.days), style: ctx.big),
          const SizedBox(height: 12),
          _Reveal(
            anim: ctx.phase(700, 1400),
            child: Text(l.yisStreakRange(l.dayLabel(s.firstDay), l.dayLabel(s.lastDay)), style: ctx.body),
          ),
        ],
      ),
    );
  }
}

class _AgeCard extends StatelessWidget {
  const _AgeCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final a = ctx.r.listeningAge!;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const SizedBox(height: 40),
          _over(ctx, l.yisAgeTitle),
          _Reveal(
            anim: ctx.phase(0, 900),
            child: Text('${a.age}', style: ctx.huge.copyWith(color: ctx.p.accent, fontSize: 110)),
          ),
          const SizedBox(height: 12),
          _Reveal(anim: ctx.phase(700, 1400), child: Text(l.yisAgeBody(a.medianYear, a.topDecade), style: ctx.body)),
          const SizedBox(height: 16),
          Text(l.yisAgeRule, style: ctx.small),
        ],
      ),
    );
  }
}

class _ListenerCard extends StatelessWidget {
  const _ListenerCard(this.ctx);

  final YisCtx ctx;

  static IconData _icon(ListenerKind k) => switch (k) {
    ListenerKind.nightOwl => Icons.nightlight_round,
    ListenerKind.albumListener => Icons.album,
    ListenerKind.explorer => Icons.explore_outlined,
    ListenerKind.repeater => Icons.repeat,
    ListenerKind.allRounder => Icons.blur_on,
  };

  @override
  Widget build(BuildContext context) {
    final p = ctx.r.listener!;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const SizedBox(height: 40),
          _Reveal(anim: ctx.phase(0, 700), child: Icon(_icon(p.kind), size: 64, color: ctx.p.accent)),
          const SizedBox(height: 20),
          Text(l.yisTypeLead, style: ctx.title),
          _Reveal(anim: ctx.phase(300, 1100), child: Text(l.yisTypeName(p.kind), style: ctx.big.copyWith(fontSize: 48))),
          const SizedBox(height: 16),
          _Reveal(anim: ctx.phase(800, 1500), child: Text(l.yisTypeReason(p), style: ctx.body)),
        ],
      ),
    );
  }
}

class _RadioCard extends StatelessWidget {
  const _RadioCard(this.ctx);

  final YisCtx ctx;

  @override
  Widget build(BuildContext context) {
    final r = ctx.r.radio!;
    final l = ctx.l;
    return YisFrame(
      ctx: ctx,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const SizedBox(height: 40),
          _over(ctx, l.yisRadioTitle),
          _Reveal(anim: ctx.phase(0, 700), child: Icon(Icons.radio, size: 56, color: ctx.p.accent)),
          const SizedBox(height: 16),
          _Reveal(anim: ctx.phase(200, 1000), child: Text(r.topStationName, style: ctx.big.copyWith(fontSize: 40))),
          Text(formatHoursMinutes(r.topStationSecs.toInt()), style: ctx.title.copyWith(color: ctx.p.accent)),
          const SizedBox(height: 20),
          _Reveal(
            anim: ctx.phase(800, 1500),
            child: Text(l.yisRadioTotal(formatHoursMinutes(r.totalSecs.toInt()), r.stations), style: ctx.body),
          ),
        ],
      ),
    );
  }
}

class _Top100Card extends StatefulWidget {
  const _Top100Card(this.ctx);

  final YisCtx ctx;

  @override
  State<_Top100Card> createState() => _Top100CardState();
}

class _Top100CardState extends State<_Top100Card> {
  bool _saving = false;
  bool _saved = false;

  void _toast(String text) {
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text), behavior: SnackBarBehavior.floating));
  }

  Future<void> _play() async {
    final ctx = widget.ctx;
    final tracks = [for (final t in ctx.r.topTracks) t.track];
    try {
      await AppState.instance.player.playContext(tracks, 0, name: ctx.l.yisPlaylistName(ctx.r.year));
    } catch (e) {
      if (mounted) _toast('$e');
    }
  }

  Future<void> _save() async {
    final ctx = widget.ctx;
    final name = ctx.l.yisPlaylistName(ctx.r.year);
    setState(() => _saving = true);
    try {
      await rust.createPlaylist(name: name, songIds: [for (final t in ctx.r.topTracks) t.track.id]);
      if (!mounted) return;
      setState(() => _saved = true);
      _toast(ctx.l.yisSaved(name));
    } catch (e) {
      if (mounted) _toast('$e');
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctx = widget.ctx;
    final l = ctx.l;
    final top = ctx.r.topTracks;
    final buttonStyle = FilledButton.styleFrom(
      backgroundColor: ctx.p.accent,
      foregroundColor: ctx.p.a,
      minimumSize: const Size.fromHeight(48),
    );
    return YisFrame(
      ctx: ctx,
      bottom: ValueListenableBuilder<bool>(
        valueListenable: AppState.instance.offline,
        builder: (context, offline, _) => Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            FilledButton.icon(
              style: buttonStyle,
              icon: const Icon(Icons.play_arrow),
              label: Text(l.yisPlay),
              onPressed: top.isEmpty ? null : _play,
            ),
            const SizedBox(height: 10),
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                foregroundColor: ctx.p.fg,
                side: BorderSide(color: ctx.p.fg.withValues(alpha: 0.5)),
                minimumSize: const Size.fromHeight(48),
              ),
              icon: _saving
                  ? SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2, color: ctx.p.fg))
                  : Icon(_saved ? Icons.check : Icons.playlist_add),
              label: Text(l.yisSaveToServer, textAlign: TextAlign.center),
              onPressed: (offline || _saving || _saved) ? null : _save,
            ),
            if (offline) ...[
              const SizedBox(height: 8),
              Text(l.yisSaveOffline, style: ctx.small),
            ],
          ],
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisTop100Title),
          Text(l.yisPlaylistName(ctx.r.year), style: ctx.big),
          const SizedBox(height: 8),
          Text(l.yisTop100Body(top.length), style: ctx.body),
          const SizedBox(height: 16),
          for (final (i, e) in top.take(5).indexed)
            _RankRow(
              ctx: ctx,
              rank: i + 1,
              name: e.track.title,
              subtitle: e.track.artist,
              coverId: e.track.coverArtId,
              showCover: true,
              plays: e.plays,
            ),
          if (top.length > 5) Text('… +${top.length - 5}', style: ctx.small),
        ],
      ),
    );
  }
}

/// Zusammenfassung als „Plakat“. Der Teil in der [RepaintBoundary] wird
/// beim Teilen als Bild gespeichert; er hat deshalb einen eigenen,
/// deckenden Hintergrund und keine Netzwerk-Bilder (die könnten im Moment
/// des Teilens noch fehlen).
class _SummaryCard extends StatefulWidget {
  const _SummaryCard(this.ctx, this.boundaryKey);

  final YisCtx ctx;
  final GlobalKey boundaryKey;

  @override
  State<_SummaryCard> createState() => _SummaryCardState();
}

class _SummaryCardState extends State<_SummaryCard> {
  static const _system = MethodChannel('musicplayer/system');
  bool _sharing = false;

  /// Bild erzeugen (3-fache Auflösung, scharf auf jedem Bildschirm) und
  /// über das Android-Teilen-Menü weitergeben (MainActivity.shareImage).
  Future<void> _share() async {
    final ctx = widget.ctx;
    final messenger = ScaffoldMessenger.of(context);
    setState(() => _sharing = true);
    try {
      final boundary = widget.boundaryKey.currentContext?.findRenderObject() as RenderRepaintBoundary?;
      if (boundary == null) throw StateError('no boundary');
      final image = await boundary.toImage(pixelRatio: 3);
      final png = await image.toByteData(format: ImageByteFormat.png);
      image.dispose();
      if (png == null) throw StateError('no png');
      await _system.invokeMethod<bool>('shareImage', {
        'bytes': png.buffer.asUint8List(),
        'text': ctx.l.yisShareText(ctx.r.year),
        'title': ctx.l.yisShare,
      });
    } catch (_) {
      messenger.showSnackBar(SnackBar(content: Text(ctx.l.yisShareFailed), behavior: SnackBarBehavior.floating));
    } finally {
      if (mounted) setState(() => _sharing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctx = widget.ctx;
    final l = ctx.l;
    final r = ctx.r;
    final p = ctx.p;
    Widget stat(String label, String value) => Expanded(
      child: Padding(
        padding: const EdgeInsets.only(bottom: 14, right: 8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(label.toUpperCase(), style: ctx.overline.copyWith(fontSize: 11)),
            const SizedBox(height: 2),
            Text(value, maxLines: 2, overflow: TextOverflow.ellipsis, style: ctx.title.copyWith(fontSize: 17)),
          ],
        ),
      ),
    );
    Widget column(String title, List<String> items) => Expanded(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(title.toUpperCase(), style: ctx.overline.copyWith(fontSize: 11)),
          const SizedBox(height: 6),
          for (final (i, s) in items.indexed)
            Padding(
              padding: const EdgeInsets.only(bottom: 4),
              child: Text('${i + 1}  $s', maxLines: 1, overflow: TextOverflow.ellipsis, style: ctx.body.copyWith(fontSize: 14)),
            ),
        ],
      ),
    );

    final poster = RepaintBoundary(
      key: widget.boundaryKey,
      child: DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(20),
          gradient: LinearGradient(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: [p.a, p.b]),
          border: Border.all(color: p.fg.withValues(alpha: 0.15)),
        ),
        child: Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  NocturneLogo(size: 26, color: p.accent),
                  const SizedBox(width: 8),
                  Text('Nocturne', style: ctx.title.copyWith(fontSize: 15)),
                ],
              ),
              const SizedBox(height: 14),
              Text(l.yisTitleYear(r.year), style: ctx.big.copyWith(fontSize: 28)),
              const SizedBox(height: 16),
              Row(
                children: [
                  stat(l.yisMinutesShort, _minutes(ctx, r.totalSecs)),
                  stat(l.yisTopGenreShort, r.topGenres.isEmpty ? '–' : r.topGenres.first.name),
                ],
              ),
              Row(
                children: [
                  stat(l.yisTopArtistShort, r.topArtists.isEmpty ? '–' : r.topArtists.first.name),
                  stat(l.yisTypeShort, r.listener == null ? '–' : l.yisTypeName(r.listener!.kind)),
                ],
              ),
              const SizedBox(height: 4),
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  column(l.yisTopArtists, [for (final a in r.topArtists.take(5)) a.name]),
                  const SizedBox(width: 12),
                  column(l.yisTopSongShort, [for (final t in r.topTracks.take(5)) t.track.title]),
                ],
              ),
            ],
          ),
        ),
      ),
    );

    return YisFrame(
      ctx: ctx,
      bottom: FilledButton.icon(
        style: FilledButton.styleFrom(
          backgroundColor: p.accent,
          foregroundColor: p.a,
          minimumSize: const Size.fromHeight(48),
        ),
        icon: _sharing
            ? SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2, color: p.a))
            : const Icon(Icons.ios_share),
        label: Text(l.yisShare),
        onPressed: _sharing ? null : _share,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _over(ctx, l.yisSummaryTitle),
          poster,
        ],
      ),
    );
  }
}
