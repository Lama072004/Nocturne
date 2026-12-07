import 'package:flutter_test/flutter_test.dart';
import 'package:musicplayer/l10n.dart';
import 'package:musicplayer/l10n/radio_l10n.dart';
import 'package:musicplayer/player/native_player.dart';

/// Tests für Radio, Autoplay und „Auf anderem Gerät weiterhören“ auf der
/// Dart-Seite (Roadmap-Punkte 2 und 3). Die eigentlichen Regeln (Reihenfolge,
/// Doppelte, Wiederholen, offline, wann gefragt wird) prüfen die Rust-Tests
/// in `core::autoplay` und `core::play_sync`; hier geht es um das, was Dart
/// selbst tut: Titelzahl aus dem Player lesen und ehrliche Hinweistexte.
void main() {
  test('Titelzahl des Players wird gelesen (Autoplay-Erkennung)', () {
    final s = NativePlayerState.fromMap({'count': 7, 'index': 6});
    expect(s.count, 7);
    // Alter Android-Teil ohne "count": 0 = löst keine Aktualisierung aus.
    expect(NativePlayerState.fromMap({}).count, 0);
  });

  group('Radio-Hinweis nennt den Ersatz beim Namen', () {
    final de = L(true);
    final en = L(false);

    test('Server ohne ähnliche Titel', () {
      final text = de.radioFallback(
        [de.sourceSameGenre, de.sourceRandom],
        hadSimilar: false,
        offline: false,
      );
      expect(text, contains('keine ähnlichen Titel'));
      expect(text, contains('gleiches Genre, zufällig aus der Bibliothek'));
    });

    test('teilweise ähnlich, teilweise Ersatz', () {
      final text = en.radioFallback(
        [en.sourceSameArtist],
        hadSimilar: true,
        offline: false,
      );
      expect(text, startsWith('Not enough similar tracks'));
    });

    test('offline: aus den Downloads', () {
      final text = de.radioFallback(
        [de.sourceRandom],
        hadSimilar: false,
        offline: true,
      );
      expect(text, startsWith('Offline aus deinen Downloads'));
    });
  });

  test('Weiterhören-Frage nennt Gerät oder sagt „anderes Gerät“', () {
    final de = L(true);
    expect(de.playSyncFrom(''), 'Auf einem anderen Gerät');
    expect(de.playSyncFrom('Pixel 7'), 'Auf „Pixel 7“');
  });
}
