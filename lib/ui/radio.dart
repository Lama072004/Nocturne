import 'package:flutter/material.dart';

import '../app_state.dart';
import '../l10n.dart';
import '../l10n/radio_l10n.dart';
import '../src/rust/api/models.dart';
import '../src/rust/api/radio.dart' as rust;

/// Startet ein Radio (Menüeintrag „Radio starten“ bei Titel, Album,
/// Künstler; Roadmap Punkt 2).
///
/// Die Auswahl macht Rust (`api::radio`): ähnliche Titel vom Server, sonst
/// benannter Ersatz (gleiches Genre, gleicher Künstler, zufällig), offline
/// nur aus Downloads. Hier wird nur abgespielt und EHRLICH gesagt, woher
/// die Titel stammen – wer „Radio“ tippt und Zufall bekommt, soll das wissen.
///
/// [seed] ist beim Titel-Radio der Titel selbst (er läuft als erster).
Future<void> startRadio(
  BuildContext context, {
  required RadioSeedKind kind,
  required String id,
  required String name,
  Track? seed,
}) async {
  final l = L.of(context);
  // Messenger VOR dem Warten holen: Das Menü-Blatt ist dann schon zu, und
  // nach dem `await` darf der Context nicht mehr benutzt werden.
  final messenger = ScaffoldMessenger.of(context);
  void say(String text, {int ms = 2500}) {
    messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text(text),
          duration: Duration(milliseconds: ms),
          behavior: SnackBarBehavior.floating,
        ),
      );
  }

  say(l.radioLoading, ms: 1200);
  final rust.RadioResult result;
  try {
    result = await rust.radio(kind: kind, id: id, seed: seed, name: name);
  } catch (_) {
    say(l.radioFailed);
    return;
  }
  // Nur der Titel selbst (Titel-Radio ohne Treffer) ist kein Radio.
  final minimum = kind == RadioSeedKind.track ? 2 : 1;
  if (result.tracks.length < minimum) {
    say(result.offline ? l.radioEmptyOffline : l.radioEmpty);
    return;
  }
  await AppState.instance.player.playContext(result.tracks, 0, name: l.radioName(name));

  final fallback = [
    for (final s in result.sources)
      switch (s) {
        rust.RadioSource.serverSimilar => null,
        rust.RadioSource.sameGenre => l.sourceSameGenre,
        rust.RadioSource.sameAlbumArtist => l.sourceSameArtist,
        rust.RadioSource.random => l.sourceRandom,
      },
  ].whereType<String>().toList();
  if (fallback.isEmpty) {
    say(l.radioSimilar, ms: 1400);
  } else {
    // Länger stehen lassen: Diesen Hinweis soll man lesen können.
    say(
      l.radioFallback(
        fallback,
        hadSimilar: result.sources.contains(rust.RadioSource.serverSimilar),
        offline: result.offline,
      ),
      ms: 4000,
    );
  }
}
