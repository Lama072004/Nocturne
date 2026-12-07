import 'package:flutter/foundation.dart';

import '../src/rust/api/edits.dart' as edits;
import '../src/rust/api/models.dart';

/// Bewertungen (1–5 Sterne) für die Anzeige – das Gegenstück zum
/// `FavoriteStore`, nach demselben Muster.
///
/// WARUM ein eigener Speicher? Titel, Alben und Künstler vom Server sind
/// unveränderlich und tragen die Bewertung vom Zeitpunkt des Ladens. Nach
/// dem Bewerten sollen alle sichtbaren Stellen (Menü, Player, Album-Kopf)
/// sofort den neuen Wert zeigen, ohne alles neu zu laden.
///
/// 0 heißt „keine Bewertung“. Offline gesetzte Bewertungen merkt Rust vor
/// und reicht sie nach; [applyPending] legt sie beim Start wieder darüber.
class RatingStore extends ChangeNotifier {
  RatingStore({bool Function()? isOffline}) : _isOffline = isOffline ?? (() => false);

  final bool Function() _isOffline;
  final Map<String, int> _overrides = {};

  /// `true`, wenn die letzte Bewertung nur vorgemerkt wurde.
  bool lastQueued = false;

  String _key(StarKind kind, String id) => '${kind.name}:$id';

  /// Aktuelle Bewertung 0–5. [fromServer] = Wert, mit dem das Ding geladen wurde.
  int rating(StarKind kind, String id, int? fromServer) =>
      _overrides[_key(kind, id)] ?? (fromServer ?? 0).clamp(0, 5);

  int trackRating(Track t) => rating(StarKind.track, t.id, t.userRating);

  /// Bewertet (0 entfernt). Optimistisch wie bei den Favoriten: Die Anzeige
  /// wechselt sofort; nur eine echte Ablehnung des Servers dreht sie zurück.
  Future<void> rate(StarKind kind, String id, int stars) async {
    final key = _key(kind, id);
    final previous = _overrides[key];
    final value = stars.clamp(0, 5);
    _overrides[key] = value;
    notifyListeners();
    try {
      final outcome = await edits.setRating(
        kind: kind,
        id: id,
        rating: value,
        offline: _isOffline(),
      );
      lastQueued = outcome == edits.SyncOutcome.queued;
    } catch (_) {
      if (previous == null) {
        _overrides.remove(key);
      } else {
        _overrides[key] = previous;
      }
      notifyListeners();
      rethrow;
    }
  }

  void applyPending(List<edits.PendingEdit> pending) {
    var changed = false;
    for (final p in pending) {
      if (p.action != edits.PendingAction.rating) continue;
      _overrides[_key(p.kind, p.itemId)] = p.value;
      changed = true;
    }
    if (changed) notifyListeners();
  }
}
