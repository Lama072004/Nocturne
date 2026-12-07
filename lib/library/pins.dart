/// Anpinnen in der Bibliothek: [PinStore] (Anzeige-Kopie der Pins aus der
/// App-Datenbank) und [pinnedFirst] (Angepinnte in Listen nach oben).
library;

import 'package:flutter/foundation.dart';

import '../src/rust/api/organize.dart' as organize;

/// Stabile Teilung: angepinnte Einträge zuerst, sonst Reihenfolge wie gehabt.
/// (In Listen der Bibliothek stehen Angepinnte oben, ohne die gewählte
/// Sortierung der übrigen zu stören.)
List<T> pinnedFirst<T>(List<T> items, bool Function(T) isPinned) => [
  ...items.where(isPinned),
  ...items.where((e) => !isPinned(e)),
];

/// Angepinnte Playlists, Alben und Künstler (Roadmap-Punkt 11).
///
/// Die Wahrheit liegt in der App-Datenbank (Tabelle `library_pins`, Rust).
/// Hier liegt eine Kopie, damit Zeilen und Menüs ohne Warten zeigen können,
/// ob etwas angepinnt ist. Nach jeder Änderung wird die Kopie aus Rust neu
/// gelesen – so stimmt die Reihenfolge immer mit der Datenbank überein.
class PinStore extends ChangeNotifier {
  List<organize.LibraryPin> _pins = const [];

  List<organize.LibraryPin> get pins => _pins;

  bool isPinned(organize.PinKind kind, String id) =>
      _pins.any((p) => p.kind == kind && p.id == id);

  /// Liest die Pins aus der Datenbank. Fehler (z. B. Datenbank noch nicht
  /// offen) lassen die alte Liste stehen.
  Future<void> load() async {
    try {
      _pins = await organize.listPins();
      notifyListeners();
    } catch (_) {}
  }

  /// Pinnt an oder löst. Gibt den neuen Zustand zurück (`true` = angepinnt).
  /// Wirft, wenn schon die Höchstzahl angepinnt ist.
  Future<bool> toggle(
    organize.PinKind kind,
    String id,
    String name, {
    String? coverArtId,
  }) async {
    final pinned = isPinned(kind, id);
    if (pinned) {
      await organize.unpinItem(kind: kind, id: id);
    } else {
      await organize.pinItem(kind: kind, id: id, name: name, coverArtId: coverArtId);
    }
    await load();
    return !pinned;
  }

  /// Neue Reihenfolge nach dem Ziehen. Die Anzeige springt sofort um; die
  /// Datenbank folgt danach.
  Future<void> reorder(List<organize.LibraryPin> order) async {
    _pins = List.unmodifiable(order);
    notifyListeners();
    await organize.reorderPins(order: order);
    await load();
  }

  /// Nach dem Löschen oder Umbenennen einer Playlist hat Rust die Pins schon
  /// angepasst; hier nur neu lesen.
  Future<void> refresh() => load();
}
