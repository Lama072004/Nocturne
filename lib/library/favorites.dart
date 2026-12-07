import 'package:flutter/foundation.dart';

import '../src/rust/api/edits.dart' as edits;
import '../src/rust/api/models.dart';

/// Favoriten-Stand für die Anzeige, inklusive offline gesetzter Herzen.
///
/// WARUM nötig? Ein `Track` vom Server ist unveränderlich und trägt den
/// Favoriten-Status vom Zeitpunkt des Ladens. Markiert der Nutzer einen
/// Titel, müssten sonst alle offenen Listen neu vom Server geladen werden,
/// nur damit das Herz richtig aussieht. Stattdessen merken wir uns hier die
/// Änderung und fragen überall über [isStarred] ab.
///
/// Offline: Rust merkt die Änderung vor (`pending_edits`) und reicht sie
/// später nach. Hier bleibt das Herz deshalb auch offline stehen; beim
/// Start legt [applyPending] noch nicht gesendete Änderungen wieder darüber.
class FavoriteStore extends ChangeNotifier {
  FavoriteStore({bool Function()? isOffline}) : _isOffline = isOffline ?? (() => false);

  /// Fragt, ob gerade sicher kein Netz da ist. Dann wird gar nicht erst
  /// versucht zu senden (spart einen Fehlversuch und damit Akku/Zeit).
  final bool Function() _isOffline;

  /// Schlüssel: "art:id", Wert: aktueller Status.
  final Map<String, bool> _overrides = {};

  /// `true`, wenn die letzte Änderung nur vorgemerkt (nicht gesendet) wurde.
  /// Die Oberfläche zeigt dann einen passenden Hinweis.
  bool lastQueued = false;

  String _key(StarKind kind, String id) => '${kind.name}:$id';

  bool isStarred(StarKind kind, String id, bool fromServer) =>
      _overrides[_key(kind, id)] ?? fromServer;

  bool isTrackStarred(Track t) => isStarred(StarKind.track, t.id, t.starred);

  /// Schaltet den Favoriten-Status um und gibt den neuen Wert zurück.
  Future<bool> toggle(StarKind kind, String id, bool fromServer) {
    final before = _overrides[_key(kind, id)] ?? fromServer;
    return set(kind, id, !before);
  }

  /// Setzt den Favoriten-Status (z. B. für mehrere ausgewählte Titel).
  ///
  /// Die Anzeige wechselt SOFORT, die Meldung an den Server läuft danach
  /// ("optimistisch"). Lehnt der Server ab, wird die Anzeige zurückgedreht
  /// und der Fehler weitergereicht. Fehlt nur das Netz, bleibt der neue
  /// Stand stehen: Er ist vorgemerkt und wird nachgereicht.
  Future<bool> set(StarKind kind, String id, bool starred) async {
    final key = _key(kind, id);
    final previous = _overrides[key];
    _overrides[key] = starred;
    notifyListeners();
    try {
      final outcome = await edits.setStarredSynced(
        kind: kind,
        id: id,
        starred: starred,
        offline: _isOffline(),
      );
      lastQueued = outcome == edits.SyncOutcome.queued;
      return starred;
    } catch (_) {
      // Ohne frühere Änderung gilt wieder der Wert vom Server.
      if (previous == null) {
        _overrides.remove(key);
      } else {
        _overrides[key] = previous;
      }
      notifyListeners();
      rethrow;
    }
  }

  /// Legt vorgemerkte (noch nicht gesendete) Favoriten über die Anzeige.
  void applyPending(List<edits.PendingEdit> pending) {
    var changed = false;
    for (final p in pending) {
      if (p.action != edits.PendingAction.star) continue;
      _overrides[_key(p.kind, p.itemId)] = p.value != 0;
      changed = true;
    }
    if (changed) notifyListeners();
  }
}
