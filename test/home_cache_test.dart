import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:musicplayer/library/home_cache.dart';
import 'package:musicplayer/src/rust/api/models.dart';

/// Tests für den Zwischenspeicher der Startseite: Serialisieren, Bindung an
/// Server und Benutzer, kaputte Daten, Löschen beim Abmelden. Alles reines
/// Dart, ohne Rust-Bibliothek.
void main() {
  const full = Album(
    id: 'al1',
    name: 'Ümlaut „Album“',
    artist: 'Band',
    artistId: 'ar1',
    coverArtId: 'co1',
    year: 1999,
    songCount: 12,
    durationSecs: 3000,
    starred: true,
    userRating: 4,
  );
  const sparse = Album(id: 'al2', name: 'Leer', starred: false);
  const url = 'https://name:geheim@musik.example';
  final anna = homeCacheOwner('subsonic', url, 'anna');
  final ben = homeCacheOwner('subsonic', url, 'ben');

  test('alle Felder überstehen Speichern und Lesen', () {
    final raw = encodeHomeCache(anna, {'recent': [full, sparse]});
    expect(decodeHomeCache(raw, anna)['recent'], [full, sparse]);
  });

  test('weder Adresse noch Zugangsdaten stehen in der Datei', () {
    final raw = encodeHomeCache(anna, {'recent': [full]});
    for (final secret in ['geheim', 'musik.example', 'anna', 'http']) {
      expect(raw, isNot(contains(secret)));
    }
  });

  test('anderer Benutzer, Server oder Servertyp sieht nichts', () {
    final raw = encodeHomeCache(anna, {'recent': [full]});
    expect(decodeHomeCache(raw, ben), isEmpty);
    expect(decodeHomeCache(raw, homeCacheOwner('subsonic', 'https://x', 'anna')), isEmpty);
    expect(decodeHomeCache(raw, homeCacheOwner('jellyfin', url, 'anna')), isEmpty);
  });

  test('kaputte Daten ergeben einen leeren Speicher statt eines Fehlers', () {
    final good = encodeHomeCache(anna, {'recent': [full]});
    for (final raw in [
      '',
      'kein json',
      '[]',
      '{}',
      good.substring(0, good.length ~/ 2),
      good.replaceFirst('"version":1', '"version":99'),
      good.replaceFirst('"id":"al1"', '"id":5'),
      '{"version":1,"owner":"$anna","sections":{"recent":[null]}}',
    ]) {
      expect(decodeHomeCache(raw, anna), isEmpty, reason: raw);
    }
  });

  group('Datei', () {
    late Directory dir;
    late File file;

    setUp(() async {
      dir = await Directory.systemTemp.createTemp('home_cache_test');
      file = File('${dir.path}/${HomeCache.fileName}');
    });
    tearDown(() => dir.delete(recursive: true));

    Future<HomeCache> open() async {
      final cache = HomeCache();
      await cache.load(dir.path);
      return cache;
    }

    test('steht nach einem Neustart wieder da, nur für denselben Benutzer', () async {
      final first = await open();
      expect(first.read(anna, 'recent'), isNull);
      first.write(anna, 'recent', [full], generation: first.generation);
      await first.write(anna, 'newest', [sparse], generation: first.generation);

      final second = await open();
      expect(second.read(anna, 'recent'), [full]);
      expect(second.read(anna, 'newest'), [sparse]);
      expect(second.read(ben, 'recent'), isNull);
    });

    test('Abmelden löscht; verspätete Antworten füllen nichts nach', () async {
      final cache = await open();
      final before = cache.generation;
      await cache.write(anna, 'recent', [full], generation: before);
      expect(await file.exists(), isTrue);

      await cache.clear();
      expect(await file.exists(), isFalse);
      await cache.write(anna, 'recent', [full], generation: before);
      expect(await file.exists(), isFalse);
      expect(cache.read(anna, 'recent'), isNull);
    });

    test('kaputte Datei wird ignoriert und überschrieben', () async {
      await file.writeAsString('{{{');
      final cache = await open();
      expect(cache.read(anna, 'recent'), isNull);
      await cache.write(anna, 'recent', [full], generation: cache.generation);
      expect((await open()).read(anna, 'recent'), [full]);
    });
  });
}
