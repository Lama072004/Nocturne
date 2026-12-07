import 'dart:math';

import '../src/rust/api/wrapped.dart';

/// Reine Hilfsfunktionen des Jahresrückblicks – ohne Widgets und ohne
/// Rust-Aufruf, damit `flutter test` sie direkt prüfen kann.
///
/// Die eigentliche Rechnung (Top-Listen, Hörertyp …) steht in Rust
/// (`rust/src/core/wrapped.rs`); hier liegt nur, was die Oberfläche selbst
/// entscheidet: Zeitzone ermitteln, Zahlen formatieren, Quiz mischen, wann
/// die Karte auf der Startseite erscheint.

/// Versatz-Wechsel der Geräte-Zeitzone zwischen [fromUtc] und [toUtc].
///
/// WARUM nicht einfach `DateTime.now().timeZoneOffset`? Das ist nur der
/// HEUTIGE Versatz. Im Dezember (Winterzeit, +1 h in Berlin) lägen alle
/// Sommer-Wiedergaben eine Stunde daneben – ein Titel um 0:30 Uhr im Juli
/// fiele auf den Vortag. Rust bekommt deshalb jeden Wechsel mit.
///
/// Vorgehen: Woche für Woche den Versatz ansehen; ändert er sich, den
/// genauen Zeitpunkt per Halbierung (auf die Minute genau) suchen. Wochen
/// reichen, weil zwei Umstellungen immer Monate auseinanderliegen. Für 16
/// Jahre sind das gut 800 Abfragen plus etwa 15 je Umstellung – einmal beim
/// Öffnen, wenige Millisekunden, kein Hintergrund-Timer.
///
/// [offsetAt] nur für Tests (simulierte Sommerzeit); Standard ist die
/// Zeitzone des Geräts.
List<TzOffset> tzOffsetsBetween(
  DateTime fromUtc,
  DateTime toUtc, {
  Duration Function(DateTime utc)? offsetAt,
}) {
  final at = offsetAt ?? (DateTime utc) => utc.toLocal().timeZoneOffset;
  int secs(DateTime d) => d.millisecondsSinceEpoch ~/ 1000;

  var prev = fromUtc.toUtc();
  var prevOffset = at(prev);
  final out = <TzOffset>[
    TzOffset(fromUtc: secs(prev), offsetMinutes: prevOffset.inMinutes),
  ];
  final end = toUtc.toUtc();
  while (prev.isBefore(end)) {
    final next = prev.add(const Duration(days: 7));
    final nextOffset = at(next);
    if (nextOffset != prevOffset) {
      // Zwischen prev (alter Versatz) und next (neuer) halbieren.
      var lo = prev;
      var hi = next;
      while (hi.difference(lo) > const Duration(minutes: 1)) {
        final mid = lo.add(Duration(microseconds: hi.difference(lo).inMicroseconds ~/ 2));
        if (at(mid) == prevOffset) {
          lo = mid;
        } else {
          hi = mid;
        }
      }
      out.add(TzOffset(fromUtc: secs(hi), offsetMinutes: nextOffset.inMinutes));
      prevOffset = nextOffset;
    }
    prev = next;
  }
  return out;
}

/// Zeitzone für alles, was der Rückblick braucht: die letzten 15 Jahre bis
/// Ende des nächsten Jahres (deckt jeden auswählbaren Rückblick ab).
List<TzOffset> deviceTzOffsets([DateTime? now]) {
  final n = now ?? DateTime.now();
  return tzOffsetsBetween(DateTime.utc(n.year - 15), DateTime.utc(n.year + 1, 12, 31));
}

/// Ab dem 15. Dezember (bis Jahresende) erscheint die Karte auf der Startseite.
bool showYearInSoundTeaser(DateTime now) => now.month == 12 && now.day >= 15;

/// Hörzeit kurz: unter einer Stunde „x min“, sonst „x h y min“.
String formatHoursMinutes(int totalSecs) {
  final minutes = totalSecs ~/ 60;
  if (minutes < 60) return '$minutes min';
  return '${minutes ~/ 60} h ${minutes % 60} min';
}

/// Tausender-Trennzeichen: Deutsch „12.345“, Englisch „12,345“.
String groupDigits(int n, {required bool german}) {
  final s = n.abs().toString();
  final sep = german ? '.' : ',';
  final buf = StringBuffer(n < 0 ? '-' : '');
  for (var i = 0; i < s.length; i++) {
    if (i > 0 && (s.length - i) % 3 == 0) buf.write(sep);
    buf.write(s[i]);
  }
  return buf.toString();
}

/// Antworten fürs Quiz „Was war dein Top-Song?“: der echte Top-Song und bis
/// zu drei weitere aus den Plätzen 2–10, zufällig gemischt.
///
/// Aus den Top 10 statt beliebiger Titel: Sonst wäre die Antwort zu leicht
/// (ein einmal gehörter Titel fällt sofort auf). Unter zwei Titeln gibt es
/// kein Quiz (leere Liste).
List<WrappedTrack> quizOptions(List<WrappedTrack> top, Random rng) {
  if (top.length < 2) return const [];
  final others = top.skip(1).take(9).toList()..shuffle(rng);
  return [top.first, ...others.take(3)]..shuffle(rng);
}

/// Welche Karten gezeigt werden, in dieser Reihenfolge.
///
/// Als eigene Funktion, damit die Regeln („Radio nur mit Radio“, „bei zu
/// wenig Daten nur Hinweis“) ohne Oberfläche testbar sind.
enum YisCard {
  intro,
  tooLittle,
  minutes,
  peaks,
  quiz,
  topSong,
  artists,
  albums,
  genres,
  monthly,
  newArtists,
  streak,
  age,
  listener,
  radio,
  top100,
  summary,
}

List<YisCard> cardsFor(YearInSound r) {
  if (!r.enoughData) {
    return [
      YisCard.intro,
      YisCard.tooLittle,
      // Radio ist eine eigene Hörzeit und braucht keine Titel-Mindestmenge.
      if (r.radio != null) YisCard.radio,
    ];
  }
  return [
    YisCard.intro,
    YisCard.minutes,
    if (r.topDay != null) YisCard.peaks,
    if (r.topTracks.length >= 2) YisCard.quiz,
    if (r.topTracks.isNotEmpty) YisCard.topSong,
    if (r.topArtists.isNotEmpty) YisCard.artists,
    if (r.topAlbums.isNotEmpty) YisCard.albums,
    if (r.topGenres.isNotEmpty) YisCard.genres,
    if (r.monthlyArtists.isNotEmpty) YisCard.monthly,
    if (r.newArtistsCount > 0) YisCard.newArtists,
    if ((r.longestStreak?.days ?? 0) >= 2) YisCard.streak,
    if (r.listeningAge != null) YisCard.age,
    if (r.listener != null) YisCard.listener,
    if (r.radio != null) YisCard.radio,
    if (r.topTracks.isNotEmpty) YisCard.top100,
    YisCard.summary,
  ];
}

/// Wie lange eine Karte von selbst stehen bleibt. `null` = wartet auf den
/// Nutzer (Quiz, Playlist, Teilen): Dort soll niemand mitten im Tippen
/// weitergeschoben werden.
Duration? cardDuration(YisCard c) => switch (c) {
  YisCard.quiz || YisCard.top100 || YisCard.summary || YisCard.tooLittle => null,
  YisCard.monthly => const Duration(seconds: 11),
  YisCard.topSong || YisCard.artists || YisCard.albums || YisCard.genres =>
    const Duration(seconds: 8),
  _ => const Duration(seconds: 6),
};
