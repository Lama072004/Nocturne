/// Zwischenspeicher der Server-Reihen auf der Startseite („zuletzt gehört“,
/// „neu hinzugefügt“).
///
/// WARUM? Beide Reihen kommen aus dem Netz. Ohne Zwischenspeicher sieht man
/// bei jedem Start erst Platzhalter. Mit ihm steht sofort der Stand vom
/// letzten Mal da; frisch geladen wird nebenbei.
///
/// WARUM eine eigene JSON-Datei statt [Prefs]? Merkzettel landen im Backup;
/// diese Daten sind nur eine Kopie vom Server und sollen weder gesichert
/// werden noch die Datenbank füllen.
///
/// SICHERHEIT: Gespeichert werden nur die Album-Felder (Kennungen, Namen).
/// Keine Adressen, keine Zugangsdaten – Cover-URLs (mit Token) erzeugt weiter
/// `rust.coverUrl` beim Anzeigen. Auch Server und Benutzer stehen nur als
/// Prüfsumme in der Datei (siehe [homeCacheOwner]).
library;

import 'dart:convert';
import 'dart:io';

import '../src/rust/api/models.dart';

/// Erhöhen, wenn sich das Format ändert: Alte Dateien gelten dann als leer.
const _version = 1;

/// Kennung für „wessen Daten sind das“: Prüfsumme (FNV-1a, 64 Bit) über
/// Servertyp, Adresse und Benutzer.
///
/// WARUM eine Prüfsumme? Eine Server-Adresse kann Zugangsdaten enthalten
/// (`https://name:passwort@host`). Zum Vergleichen braucht es den Klartext
/// nicht, also kommt er gar nicht erst auf die Platte. Ein eigenes Paket für
/// kryptografische Prüfsummen lohnt dafür nicht.
String homeCacheOwner(String kind, String serverUrl, String username) {
  var hash = 0xcbf29ce484222325;
  for (final byte in utf8.encode('$kind\n$serverUrl\n$username')) {
    hash = (hash ^ byte) * 0x100000001b3;
  }
  return hash.toRadixString(16);
}

Map<String, Object?> _albumToJson(Album a) => {
  'id': a.id,
  'name': a.name,
  'artist': a.artist,
  'artistId': a.artistId,
  'coverArtId': a.coverArtId,
  'year': a.year,
  'songCount': a.songCount,
  'durationSecs': a.durationSecs,
  'starred': a.starred,
  'userRating': a.userRating,
};

Album _albumFromJson(Map<String, dynamic> j) => Album(
  id: j['id'] as String,
  name: j['name'] as String,
  artist: j['artist'] as String?,
  artistId: j['artistId'] as String?,
  coverArtId: j['coverArtId'] as String?,
  year: j['year'] as int?,
  songCount: j['songCount'] as int?,
  durationSecs: j['durationSecs'] as int?,
  starred: j['starred'] as bool,
  userRating: j['userRating'] as int?,
);

String encodeHomeCache(String owner, Map<String, List<Album>> sections) =>
    jsonEncode({
      'version': _version,
      'owner': owner,
      'sections': {
        for (final e in sections.entries)
          e.key: [for (final a in e.value) _albumToJson(a)],
      },
    });

/// Liest den Dateiinhalt. Leer bei fremdem Besitzer, altem Format oder
/// kaputten Daten: Ein Zwischenspeicher darf nie den Start stören, er wird
/// dann einfach beim nächsten Laden neu geschrieben.
Map<String, List<Album>> decodeHomeCache(String raw, String owner) {
  try {
    final root = jsonDecode(raw) as Map<String, dynamic>;
    if (root['version'] != _version || root['owner'] != owner) return {};
    return {
      for (final e in (root['sections'] as Map<String, dynamic>).entries)
        e.key: [
          for (final a in e.value as List)
            _albumFromJson(a as Map<String, dynamic>),
        ],
    };
  } catch (_) {
    return {};
  }
}

/// Hält den Dateiinhalt im Speicher, damit die Startseite schon beim ersten
/// Bild ohne Warten lesen kann.
class HomeCache {
  HomeCache();
  static final HomeCache instance = HomeCache();

  static const fileName = 'home_cache.json';

  File? _file;
  String? _raw;

  /// Wem [_sections] gehört; `null` = noch nicht ausgewertet.
  String? _owner;
  Map<String, List<Album>> _sections = {};

  /// Schreibvorgänge laufen nacheinander, sonst könnten sich zwei Reihen
  /// gegenseitig eine halbe Datei hinterlassen.
  Future<void> _pending = Future.value();

  /// Wird beim Löschen hochgezählt. Eine Antwort, die vor dem Abmelden
  /// angefragt wurde, darf den Speicher danach nicht wieder füllen.
  int get generation => _generation;
  int _generation = 0;

  /// Einmal beim Start mit dem privaten App-Verzeichnis aufrufen.
  Future<void> load(String directory) async {
    final file = File('$directory/$fileName');
    _file = file;
    _owner = null;
    _sections = {};
    try {
      _raw = await file.readAsString();
    } catch (_) {
      _raw = null; // Noch keine Datei oder nicht lesbar.
    }
  }

  void _use(String owner) {
    if (_owner == owner) return;
    _owner = owner;
    final raw = _raw;
    _sections = raw == null ? {} : decodeHomeCache(raw, owner);
  }

  /// Stand vom letzten Mal, `null` = nichts gespeichert.
  List<Album>? read(String owner, String section) {
    _use(owner);
    return _sections[section];
  }

  /// Merkt sich einen frischen Stand. [generation] ist der Wert von VOR der
  /// Netzanfrage. Unveränderte Inhalte werden nicht neu geschrieben.
  Future<void> write(
    String owner,
    String section,
    List<Album> albums, {
    required int generation,
  }) {
    if (generation != _generation) return _pending;
    _use(owner);
    _sections[section] = List.of(albums);
    final raw = encodeHomeCache(owner, _sections);
    if (raw == _raw) return _pending;
    _raw = raw;
    return _enqueue((file) async {
      // Erst daneben schreiben, dann umbenennen: Wird die App mittendrin
      // beendet, bleibt die alte Datei ganz.
      final temp = File('${file.path}.tmp');
      await temp.writeAsString(raw, flush: true);
      await temp.rename(file.path);
    });
  }

  /// Beim Abmelden: Speicher und Datei leeren.
  Future<void> clear() {
    _generation++;
    _owner = null;
    _raw = null;
    _sections = {};
    return _enqueue((file) async {
      if (await file.exists()) await file.delete();
    });
  }

  Future<void> _enqueue(Future<void> Function(File file) action) {
    final file = _file;
    if (file == null) return _pending;
    // Fehler (z. B. Speicher voll) schlucken: Ohne Zwischenspeicher geht
    // alles weiter, nur eben nicht sofort.
    return _pending = _pending.then((_) => action(file)).catchError((_) {});
  }
}
