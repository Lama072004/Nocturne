/// Radiosender des Servers (Roadmap Punkt 2b): [StationStore] hält die
/// Anzeige-Kopie der Senderliste und der Hörzeiten.
///
/// Die Wahrheit liegt beim Server (Liste) bzw. in der App-Datenbank
/// (Hörzeit, geschrieben vom Android-Dienst). Aktualisiert wird NUR bei einem
/// Anlass – Bibliothek geöffnet, nach unten gezogen, Netz zurück, Radio
/// angehalten –, nie per Timer (Akku).
library;

import 'package:flutter/foundation.dart';

import '../player/player_controller.dart';
import '../src/rust/api/models.dart';
import '../src/rust/api/stations.dart' as rust;

class StationStore extends ChangeNotifier {
  StationStore({required this.player}) {
    player.addListener(_onPlayer);
  }

  final PlayerController player;

  rust.StationList _list = const rust.StationList(
    supported: false,
    canEdit: false,
    stations: [],
  );

  /// Gehörte Sekunden je Sender-ID (gesamter Zeitraum).
  Map<String, int> _listened = const {};

  List<Station> get stations => _list.stations;

  /// Darf dieses Konto Sender anlegen, ändern und löschen (Admin)?
  bool get canEdit => _list.supported && _list.canEdit;

  /// Den Bereich zeigen? Nur wenn der Server Sender kann UND welche hat.
  bool get visible => _list.supported && _list.stations.isNotEmpty;

  int listenedSecs(String stationId) => _listened[stationId] ?? 0;

  bool _wasAudible = false;
  Future<void>? _refreshing;

  /// Endet der Radio-Ton, hat der Dienst gerade Hörzeit gespeichert.
  void _onPlayer() {
    final audible = player.isRadio && player.state.isPlaying;
    if (_wasAudible && !audible) loadListenTimes();
    _wasAudible = audible;
  }

  /// Erst der Zwischenspeicher (sofort, auch offline), dann der Server.
  Future<void> load() async {
    try {
      // Der Zwischenspeicher gilt je Konto: Nach einem Kontowechsel
      // verschwinden die alten Sender damit sofort.
      _list = await rust.cachedStations();
      notifyListeners();
    } catch (_) {}
    await loadListenTimes();
    await refresh();
  }

  /// Liste vom Server holen. Fehler (offline, abgemeldet) lassen die alte
  /// Liste stehen. Gleichzeitige Aufrufe teilen sich eine Anfrage.
  Future<void> refresh() => _refreshing ??= _fetch().whenComplete(() {
    _refreshing = null;
  });

  Future<void> _fetch() async {
    try {
      _list = await rust.refreshStations();
      notifyListeners();
    } catch (_) {}
  }

  Future<void> loadListenTimes() async {
    try {
      final times = await rust.stationListenTimes();
      _listened = {for (final t in times) t.stationId: t.secs};
      notifyListeners();
    } catch (_) {}
  }

  /// Legt an ([id] = null) oder ändert. Wirft bei Netz-/Serverfehlern.
  Future<rust.StationWrite> save({
    String? id,
    required String name,
    required String streamUrl,
    String? homePageUrl,
  }) async {
    final result = await rust.saveStation(
      id: id,
      name: name,
      streamUrl: streamUrl,
      homePageUrl: homePageUrl,
    );
    // Auch bei "nicht erlaubt": Dann verschwinden die Knöpfe.
    await _reloadAfterWrite();
    return result;
  }

  Future<rust.StationWrite> delete(String id) async {
    final result = await rust.deleteStation(id: id);
    await _reloadAfterWrite();
    return result;
  }

  /// Nach einer Änderung nicht an eine ältere, noch laufende Anfrage hängen:
  /// Sie könnte den Stand VOR der Änderung liefern.
  Future<void> _reloadAfterWrite() async {
    await _refreshing;
    await refresh();
  }

  @override
  void dispose() {
    player.removeListener(_onPlayer);
    super.dispose();
  }
}
