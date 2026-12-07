import 'package:flutter/material.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/edit_l10n.dart';
import '../../l10n/library_l10n.dart';
import '../../l10n/stations_l10n.dart';
import '../../library/pins.dart' show pinnedFirst;
import '../../prefs.dart';
import '../../src/rust/api/edits.dart' as edits;
import '../../src/rust/api/library.dart' as rust;
import '../../src/rust/api/local.dart' as local;
import '../../src/rust/api/models.dart';
import '../../src/rust/api/organize.dart' as organize;
import '../../src/rust/api/settings.dart' show SwipeAction;
import '../../src/rust/api/smart.dart' as smart;
import '../actions.dart';
import '../widgets/album_widgets.dart';
import '../widgets/async_view.dart';
import '../widgets/context_menu.dart';
import '../widgets/cover.dart';
import '../widgets/playlist_row.dart';
import '../widgets/profile_button.dart';
import '../widgets/station_widgets.dart';
import '../widgets/track_tile.dart';
import 'downloads_screen.dart';
import 'smart_playlist_screens.dart';
import 'track_list_screen.dart';

/// Die Namen der Filter-Chips in der Reihenfolge, in der sie erscheinen.
/// Dieselben Namen stehen im Merkzettel (`library.filter`, `library.sort.<chip>`,
/// `library.view.<chip>`), deshalb dürfen sie nicht umbenannt werden.
/// Der Chip `stations` erscheint nur, wenn der Server Radiosender hat.
const _kChips = ['playlists', 'albums', 'artists', 'downloaded', 'favorites', 'smart', 'stations'];

/// Ergebnis eines einzelnen Ladeschritts: Daten ODER Fehler.
///
/// WARUM: Die Übersicht lädt mehrere Teile (Smart-Playlists, Playlists,
/// Alben). Schlägt einer fehl, sollen die anderen trotzdem erscheinen; der
/// kaputte Teil zeigt nur bei sich "Erneut versuchen".
class _Part<T> {
  const _Part.ok(this.data) : error = null;
  const _Part.fail(this.error) : data = null;

  final T? data;
  final Object? error;
}

/// Alle Teile der Übersicht (ohne Chip). Teile, die offline nicht gehen,
/// sind `null` und werden gar nicht erst gezeigt (kein Fehler).
class _Overview {
  const _Overview({this.smartLists, this.playlists, required this.albums, this.folders = const []});

  final _Part<List<smart.SmartPlaylist>>? smartLists;
  final _Part<List<Playlist>>? playlists;
  final _Part<List<Album>> albums;

  /// Playlist-Ordner (lokal). Fehler beim Lesen = einfach keine Ordner.
  final List<organize.PlaylistFolder> folders;
}

/// Daten des Playlists-Chips: Playlists vom Server plus lokale Ordner.
class _PlaylistData {
  const _PlaylistData(this.playlists, this.folders);

  final List<Playlist> playlists;
  final List<organize.PlaylistFolder> folders;
}

/// Ordner sind lokal; schlägt das Lesen fehl, zeigt die Liste eben keine.
Future<List<organize.PlaylistFolder>> _foldersOrEmpty() async {
  try {
    return await organize.listPlaylistFolders();
  } catch (_) {
    return const [];
  }
}

/// Bibliothek-Tab.
///
/// Ohne aktiven Chip zeigt er eine Übersicht (Lieblingssongs, Smart-
/// Playlists, Playlists, Alben). Mit Chip zeigt er genau eine Art Inhalt mit
/// eigener Sortierung und Ansicht. Alben und Künstler kommen aus der lokalen
/// Kopie der Bibliothek: sofort da und auch offline nutzbar.
class LibraryScreen extends StatefulWidget {
  const LibraryScreen({super.key});

  @override
  State<LibraryScreen> createState() => _LibraryScreenState();
}

class _LibraryScreenState extends State<LibraryScreen> {
  final _app = AppState.instance;
  final _prefs = Prefs.instance;

  /// Aktiver Chip oder `null` (= Übersicht).
  String? _filter;

  /// Lokales Filterfeld (Lupe in der Kopfzeile).
  bool _searching = false;
  final _queryController = TextEditingController();
  String _query = '';

  /// Daten des aktuellen Chips. Wird bei jedem Wechsel/Neuladen ersetzt.
  late Future<Object?> _future;

  /// `true`, solange die lokale Kopie zum ersten Mal vom Server geholt wird.
  /// Dann zeigt die Ladeanzeige den passenden Text.
  bool _syncing = false;

  @override
  void initState() {
    super.initState();
    final saved = _prefs.get('library.filter');
    _filter = _kChips.contains(saved) ? saved : null;
    _future = _load();
    // Wechselt der Netzstatus, passen sich die Inhalte an (offline gibt es
    // z. B. keine Server-Playlists).
    _app.offline.addListener(_reload);
    // Angepinntes steht oben: Ändert es sich, nur neu zeichnen (die Daten
    // selbst bleiben dieselben, kein Neuladen nötig).
    _app.pins.addListener(_onPins);
    // Radiosender: erst aus dem Zwischenspeicher, dann vom Server.
    _app.stations.addListener(_onStations);
    _app.stations.load().then((_) {
      _stationsLoaded = true;
      _onStations();
    });
  }

  /// Erst nach dem ersten Laden steht fest, ob es Sender gibt.
  bool _stationsLoaded = false;

  void _onStations() {
    if (!mounted) return;
    // Der gewählte Bereich ist verschwunden (letzter Sender gelöscht oder
    // anderer Server) -> zurück zur Übersicht statt leerer Seite.
    if (_filter == 'stations' && _stationsLoaded && !_app.stations.visible) {
      _setFilter(null);
    } else {
      setState(() {});
    }
  }

  void _onPins() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _app.offline.removeListener(_reload);
    _app.pins.removeListener(_onPins);
    _app.stations.removeListener(_onStations);
    _queryController.dispose();
    super.dispose();
  }

  // ---------------------------------------------------------------------
  // Merkzettel
  // ---------------------------------------------------------------------

  /// Sortierung des Chips; Voreinstellung 'name'.
  String _sortOf(String chip) => _prefs.get('library.sort.$chip') ?? 'name';

  bool get _isGrid => _prefs.get('library.view.albums') == 'grid';

  local.AlbumSort get _albumSort => switch (_sortOf('albums')) {
    'artist' => local.AlbumSort.artist,
    'year' => local.AlbumSort.yearNewest,
    'added' => local.AlbumSort.addedNewest,
    _ => local.AlbumSort.name,
  };

  // ---------------------------------------------------------------------
  // Laden
  // ---------------------------------------------------------------------

  void _reload() {
    if (!mounted) return;
    setState(() {
      _future = _load();
    });
  }

  void _setFilter(String? chip) {
    // Leer = keiner. `null` löscht den Eintrag im Merkzettel.
    _prefs.set('library.filter', chip);
    setState(() {
      _filter = chip;
      // Die Smart-Liste hat ihr eigenes Layout; ein Filterfeld würde dort
      // nichts tun.
      if (chip == 'smart') _closeSearch();
      _future = _load();
    });
  }

  void _closeSearch() {
    _searching = false;
    _queryController.clear();
    _query = '';
  }

  Future<Object?> _load() {
    switch (_filter) {
      case null:
        return _loadOverview();
      case 'albums':
        return _syncedLocal(() => local.localAlbums(sort: _albumSort));
      case 'artists':
        return _syncedLocal(local.localArtists);
      case 'playlists':
        if (_app.offline.value) return Future.value(null);
        return Future.wait([rust.playlists(), _foldersOrEmpty()]).then(
          (r) => _PlaylistData(r[0] as List<Playlist>, r[1] as List<organize.PlaylistFolder>),
        );
      case 'favorites':
        return _app.offline.value ? Future.value(null) : rust.starred();
      default:
        // Heruntergeladen und Smart laden selbst bzw. hören auf `downloads`.
        return Future.value(null);
    }
  }

  /// Liest aus der lokalen Kopie. Ist sie leer und wir sind online, wird sie
  /// zuerst vom Server geholt. WARUM hier: Beim allerersten Öffnen soll der
  /// Nutzer nicht vor einer leeren Seite stehen, sondern sofort sehen, dass
  /// etwas passiert.
  Future<T> _syncedLocal<T>(Future<T> Function() fetch) async {
    final info = await smart.librarySyncInfo();
    if (info.trackCount == 0 && !_app.offline.value) {
      if (mounted) setState(() => _syncing = true);
      try {
        await smart.syncLibrary();
      } finally {
        if (mounted) setState(() => _syncing = false);
      }
    }
    return fetch();
  }

  Future<_Part<T>> _try<T>(Future<T> f) async {
    try {
      return _Part<T>.ok(await f);
    } catch (e) {
      return _Part<T>.fail(e);
    }
  }

  Future<_Overview> _loadOverview() async {
    final offline = _app.offline.value;
    // Alle Teile gleichzeitig starten, dann erst warten.
    final smartF = offline ? null : _try(smart.listSmartPlaylists());
    final playlistsF = offline ? null : _try(rust.playlists());
    final albumsF = _try(_syncedLocal(() => local.localAlbums(sort: local.AlbumSort.addedNewest)));
    final foldersF = offline ? Future.value(const <organize.PlaylistFolder>[]) : _foldersOrEmpty();
    return _Overview(
      smartLists: await smartF,
      playlists: await playlistsF,
      albums: await albumsF,
      folders: await foldersF,
    );
  }

  /// Nach unten ziehen: Alben/Künstler bekommen frische Daten vom Server
  /// (nur online), alles andere lädt seine Liste neu.
  Future<void> _refresh() async {
    // Senderliste und Hörzeiten gehören zur Übersicht und zu ihrem Chip.
    if (_filter == null || _filter == 'stations') {
      await _app.stations.refresh();
      await _app.stations.loadListenTimes();
    }
    final canSync = _filter == null || _filter == 'albums' || _filter == 'artists';
    if (canSync && !_app.offline.value) {
      try {
        await smart.syncLibrary();
      } catch (e) {
        if (mounted) showToast(context, '$e');
      }
    }
    if (!mounted) return;
    _reload();
    try {
      await _future;
    } catch (_) {
      // Der Fehler wird in der Liste selbst angezeigt.
    }
  }

  // ---------------------------------------------------------------------
  // Aktionen
  // ---------------------------------------------------------------------

  Future<void> _newPlaylist() async {
    final l = L.of(context);
    final name = await showDialog<String>(
      context: context,
      builder: (_) => const _NameDialog(),
    );
    if (name == null || name.isEmpty) return;
    // Plex kann keine leere Playlist anlegen: ehrlich sagen statt scheitern.
    if (!edits.serverCapabilities().emptyPlaylists) {
      if (mounted) showToast(context, l.emptyPlaylistPlex);
      return;
    }
    try {
      await rust.createPlaylist(name: name, songIds: []);
      if (!mounted) return;
      showToast(context, l.libPlaylistCreated(name));
      // Nur dort neu laden, wo Playlists sichtbar sind.
      if (_filter == null || _filter == 'playlists') _reload();
    } catch (e) {
      if (mounted) showToast(context, '$e');
    }
  }

  /// Der "+"-Knopf. Wer Sender anlegen darf, wählt zuerst, was es sein soll.
  /// WARUM hier? Ohne Sender ist der Bereich ausgeblendet – der erste Sender
  /// braucht einen Weg, der immer da ist.
  void _add(L l) {
    if (!_app.stations.canEdit) {
      _newPlaylist();
      return;
    }
    showSimpleMenu(
      context,
      title: l.library,
      entries: [
        TrackMenuExtra(
          icon: Icons.playlist_add,
          label: l.stationNewPlaylistChoice,
          onTap: _newPlaylist,
        ),
        TrackMenuExtra(
          icon: Icons.radio,
          label: l.stationNew,
          onTap: () => showStationDialog(context),
        ),
      ],
    );
  }

  void _push(Widget page) => Navigator.of(context).push(MaterialPageRoute(builder: (_) => page));

  void _openLiked(L l) => _push(
    TrackListScreen(title: l.likedSongs, load: () async => (await rust.starred()).tracks),
  );

  void _openSmart(smart.SmartPlaylist p) => _push(
    TrackListScreen(title: p.name, load: () => smart.evaluateSmartPlaylist(id: p.id)),
  );

  /// Playlist öffnen; danach neu laden (Anzahl, Name oder die Playlist
  /// selbst können sich beim Bearbeiten geändert haben).
  void _openPlaylist(Playlist p) => openPlaylist(context, p, onChanged: _reload);

  void _openFolder(organize.PlaylistFolder f, List<Playlist> all) => Navigator.of(context)
      .push(MaterialPageRoute(builder: (_) => FolderScreen(folderId: f.id, playlists: all)))
      .then((_) => _reload());

  Future<void> _newFolder() async {
    if (await createFolderFlow(context)) _reload();
  }

  /// Öffnet einen angepinnten Eintrag. Name und Cover kommen aus dem Pin,
  /// der Rest lädt die jeweilige Seite selbst.
  void _openPin(L l, organize.LibraryPin pin) {
    final offline = _app.offline.value;
    switch (pin.kind) {
      case organize.PinKind.album:
        openAlbum(context, pin.id);
      case organize.PinKind.artist:
        openArtist(context, pin.id);
      case organize.PinKind.smart:
        if (offline) {
          showToast(context, l.offlineNotAvailable);
          return;
        }
        _push(TrackListScreen(title: pin.name, load: () => smart.evaluateSmartPlaylist(id: pin.id)));
      case organize.PinKind.playlist:
        if (offline) {
          showToast(context, l.offlineNotAvailable);
          return;
        }
        // `readOnly: false` ist nur der Startwert: Die Seite lädt den
        // echten Stand vom Server, bevor Bearbeiten-Knöpfe erscheinen.
        _openPlaylist(Playlist(id: pin.id, name: pin.name, coverArtId: pin.coverArtId, readOnly: false));
    }
  }

  /// Menü eines angepinnten Eintrags: lösen oder Reihenfolge ändern.
  void _pinMenu(L l, organize.LibraryPin pin) => showSimpleMenu(
    context,
    title: pin.name,
    coverId: pin.coverArtId,
    entries: [
      TrackMenuExtra(
        icon: Icons.push_pin_outlined,
        label: l.unpin,
        onTap: () => _app.pins.toggle(pin.kind, pin.id, pin.name).catchError((_) => false),
      ),
      TrackMenuExtra(
        icon: Icons.swap_vert,
        label: l.reorderPins,
        onTap: () => _push(const _PinOrderScreen()),
      ),
    ],
  );

  /// Menü einer Smart-Playlist-Zeile (nur Anpinnen; Bearbeiten geht über
  /// die Smart-Liste).
  void _smartMenu(L l, smart.SmartPlaylist p) {
    final pinned = _app.pins.isPinned(organize.PinKind.smart, p.id);
    showSimpleMenu(
      context,
      title: p.name,
      entries: [
        TrackMenuExtra(
          icon: pinned ? Icons.push_pin : Icons.push_pin_outlined,
          label: pinned ? l.unpin : l.pin,
          onTap: () => runSwipeAction(
            context,
            SwipeAction.togglePin,
            tracks: () async => const <Track>[],
            pin: (kind: organize.PinKind.smart, id: p.id, name: p.name, coverArtId: null),
          ),
        ),
      ],
    );
  }

  // ---------------------------------------------------------------------
  // Hilfen für die Anzeige
  // ---------------------------------------------------------------------

  /// Trifft [name] das Filterfeld? Ohne Eingabe trifft alles.
  bool _matches(String name) => _query.isEmpty || name.toLowerCase().contains(_query.toLowerCase());

  String _chipLabel(L l, String chip) => switch (chip) {
    'playlists' => l.playlists,
    'albums' => l.albums,
    'artists' => l.artists,
    'downloaded' => l.libChipDownloaded,
    'favorites' => l.favorites,
    'stations' => l.stationsTitle,
    _ => l.libChipSmart,
  };

  /// Scrollbare Seite mit Ziehen-zum-Aktualisieren. `AlwaysScrollable`, damit
  /// man auch bei kurzer Liste ziehen kann.
  Widget _scroll(List<Widget> slivers) => RefreshIndicator(
    onRefresh: _refresh,
    child: CustomScrollView(
      physics: const AlwaysScrollableScrollPhysics(),
      slivers: [...slivers, const SliverToBoxAdapter(child: SizedBox(height: 16))],
    ),
  );

  /// Leerer Zustand, der trotzdem nach unten gezogen werden kann.
  Widget _emptyScroll(Widget hint) => RefreshIndicator(
    onRefresh: _refresh,
    child: CustomScrollView(
      physics: const AlwaysScrollableScrollPhysics(),
      slivers: [SliverFillRemaining(hasScrollBody: false, child: hint)],
    ),
  );

  Widget _offlineHint(L l) => EmptyHint(
    icon: Icons.cloud_off_outlined,
    text: l.offlineNotAvailable,
    detail: l.offlineBanner,
    action: FilledButton.icon(
      icon: const Icon(Icons.download_done),
      label: Text(l.libGoToDownloads),
      onPressed: () => _setFilter('downloaded'),
    ),
  );

  /// Kleine Fehlerzeile innerhalb der Übersicht.
  Widget _inlineError(Object error) => SliverToBoxAdapter(
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: Row(
        children: [
          Expanded(
            child: Text(
              '$error',
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                color: Theme.of(context).colorScheme.error,
              ),
            ),
          ),
          TextButton(onPressed: _reload, child: Text(L.of(context).retry)),
        ],
      ),
    ),
  );

  // ---------------------------------------------------------------------
  // Bauen
  // ---------------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    return Scaffold(
      appBar: AppBar(
        leading: const ProfileButton(),
        leadingWidth: 60,
        title: Text(l.library, style: const TextStyle(fontWeight: FontWeight.bold)),
        actions: [
          if (_filter != 'smart')
            IconButton(
              tooltip: l.libFilterTooltip,
              icon: Icon(_searching ? Icons.search_off : Icons.search),
              onPressed: () => setState(() {
                if (_searching) {
                  _closeSearch();
                } else {
                  _searching = true;
                }
              }),
            ),
          ValueListenableBuilder<bool>(
            valueListenable: _app.offline,
            builder: (context, offline, _) => IconButton(
              tooltip: l.libNewPlaylistTooltip,
              icon: const Icon(Icons.add),
              // Eine Playlist anlegen geht nur auf dem Server.
              onPressed: offline ? null : () => _add(l),
            ),
          ),
        ],
      ),
      body: Column(
        children: [
          if (_searching)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
              child: TextField(
                controller: _queryController,
                autofocus: true,
                onChanged: (v) => setState(() => _query = v.trim()),
                decoration: InputDecoration(
                  hintText: l.libFilterHint,
                  prefixIcon: const Icon(Icons.search),
                  isDense: true,
                  border: OutlineInputBorder(borderRadius: BorderRadius.circular(24)),
                ),
              ),
            ),
          _buildChips(l),
          _buildToolbar(l),
          Expanded(child: _buildContent(l)),
        ],
      ),
    );
  }

  /// Chip-Reihe. Ist ein Chip aktiv, steht ganz links ein rundes ×.
  Widget _buildChips(L l) {
    final theme = Theme.of(context);
    return SizedBox(
      height: 52,
      child: ListView(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.symmetric(horizontal: 12),
        children: [
          if (_filter != null)
            Center(
              child: Padding(
                padding: const EdgeInsets.only(right: 4),
                child: Tooltip(
                  message: l.libClearFilter,
                  child: Material(
                    color: theme.colorScheme.surfaceContainerHighest,
                    shape: const CircleBorder(),
                    child: InkWell(
                      customBorder: const CircleBorder(),
                      onTap: () => _setFilter(null),
                      // 48 x 48 Berührungsfläche, auch wenn der Kreis kleiner wirkt.
                      child: const SizedBox(
                        width: 48,
                        height: 48,
                        child: Icon(Icons.close, size: 20),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          for (final chip in _kChips)
            if (chip != 'stations' || _app.stations.visible) Padding(
              padding: const EdgeInsets.symmetric(horizontal: 4),
              child: Center(
                child: FilterChip(
                  label: Text(_chipLabel(l, chip)),
                  selected: _filter == chip,
                  showCheckmark: false,
                  onSelected: (_) => _setFilter(_filter == chip ? null : chip),
                ),
              ),
            ),
        ],
      ),
    );
  }

  /// Zeile unter den Chips: links Sortierung, rechts Liste/Raster.
  /// Erscheint nur dort, wo sie etwas bewirkt.
  Widget _buildToolbar(L l) {
    final chip = _filter;
    if (chip != 'albums' && chip != 'playlists' && chip != 'artists') {
      return const SizedBox.shrink();
    }
    final options = chip == 'albums'
        ? {
            'name': l.libSortName,
            'artist': l.libSortArtist,
            'year': l.libSortYear,
            'added': l.libSortAdded,
          }
        : {'name': l.libSortName};
    final current = options.containsKey(_sortOf(chip!)) ? _sortOf(chip) : 'name';
    final theme = Theme.of(context);

    return Padding(
      padding: const EdgeInsets.only(left: 16, right: 4),
      child: Row(
        children: [
          PopupMenuButton<String>(
            tooltip: l.sortBy,
            initialValue: current,
            onSelected: (v) {
              _prefs.set('library.sort.$chip', v);
              // Alben werden nach der Sortierung neu aus der Datenbank gelesen.
              _reload();
            },
            itemBuilder: (_) => [
              for (final e in options.entries) PopupMenuItem(value: e.key, child: Text(e.value)),
            ],
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 48),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Icon(Icons.swap_vert, size: 20),
                  const SizedBox(width: 6),
                  Text(options[current]!, style: theme.textTheme.labelLarge),
                ],
              ),
            ),
          ),
          const Spacer(),
          // Ordner gibt es nur für Playlists (lokal in der App gespeichert).
          if (chip == 'playlists')
            TextButton.icon(
              icon: const Icon(Icons.create_new_folder_outlined, size: 20),
              label: Text(l.newFolder),
              onPressed: _newFolder,
            ),
          // Raster/Liste ergibt nur bei Alben Sinn (Cover als Hauptsache).
          if (chip == 'albums')
            IconButton(
              tooltip: _isGrid ? l.libViewList : l.libViewGrid,
              icon: Icon(_isGrid ? Icons.view_list : Icons.grid_view),
              onPressed: () {
                _prefs.set('library.view.albums', _isGrid ? 'list' : 'grid');
                setState(() {});
              },
            ),
        ],
      ),
    );
  }

  Widget _buildContent(L l) {
    final filter = _filter;
    if (filter == 'smart') return const SmartPlaylistList();
    if (filter == 'downloaded') return _buildDownloaded(l);
    // Sender liegen im StationStore, nicht im Future der übrigen Chips.
    if (filter == 'stations') return _buildStations(l);

    return ValueListenableBuilder<bool>(
      valueListenable: _app.offline,
      builder: (context, offline, _) {
        // Playlists und Favoriten liegen nur auf dem Server.
        if (offline && (filter == 'playlists' || filter == 'favorites')) {
          return _offlineHint(l);
        }
        return FutureBuilder<Object?>(
          future: _future,
          builder: (context, snap) {
            if (snap.hasError) {
              return Center(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Padding(
                      padding: const EdgeInsets.all(24),
                      child: Text('${snap.error}', textAlign: TextAlign.center),
                    ),
                    FilledButton(onPressed: _reload, child: Text(l.retry)),
                  ],
                ),
              );
            }
            if (snap.connectionState != ConnectionState.done) return _buildLoading(l);
            final data = snap.data;
            return switch (filter) {
              null => _buildOverview(l, data as _Overview, offline),
              'albums' => _buildAlbums(l, data as List<Album>, offline),
              'artists' => _buildArtists(l, data as List<Artist>, offline),
              'playlists' => _buildPlaylists(l, data as _PlaylistData),
              _ => _buildFavorites(l, data as Starred),
            };
          },
        );
      },
    );
  }

  Widget _buildLoading(L l) => Center(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        const CircularProgressIndicator(),
        // Beim ersten Abgleich dauert es länger: dann sagen, worauf wir warten.
        if (_syncing) ...[
          const SizedBox(height: 16),
          Text(l.libLoading),
        ],
      ],
    ),
  );

  // ---------------------------------------------------------------------
  // Inhalte
  // ---------------------------------------------------------------------

  Widget _sectionHeader(String text) => SliverToBoxAdapter(
    child: Padding(
      padding: const EdgeInsets.fromLTRB(16, 20, 16, 8),
      child: Text(
        text,
        style: Theme.of(context).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.bold),
      ),
    ),
  );

  /// Lange Liste mit fester Zeilenhöhe (flüssiges Scrollen auch bei
  /// tausenden Einträgen: Flutter muss die Höhe nicht messen).
  Widget _fixedList(int count, Widget Function(int) item, {double extent = kCollectionRowHeight}) =>
      SliverFixedExtentList(
        itemExtent: extent,
        delegate: SliverChildBuilderDelegate((_, i) => item(i), childCount: count),
      );

  Widget _likedTile(L l) => SliverToBoxAdapter(
    child: _CollectionTile(
      leading: _IconBox(
        icon: Icons.favorite,
        background: Theme.of(context).colorScheme.primary,
        foreground: Theme.of(context).colorScheme.onPrimary,
      ),
      title: l.likedSongs,
      onTap: () => _openLiked(l),
    ),
  );

  Widget _smartTile(smart.SmartPlaylist p) => _CollectionTile(
    leading: _IconBox(
      icon: Icons.auto_awesome,
      background: Theme.of(context).colorScheme.surfaceContainerHighest,
      foreground: Theme.of(context).colorScheme.primary,
    ),
    title: p.name,
    onTap: () => _openSmart(p),
    onLongPress: () => _smartMenu(L.of(context), p),
  );

  Widget _playlistTile(L l, Playlist p) => PlaylistRow(key: ValueKey(p.id), playlist: p, onChanged: _reload);

  /// Zeile eines angepinnten Eintrags. Die Form des Bildes verrät die Art
  /// (rund = Künstler, Symbol = Smart-Playlist, eckig = Album/Playlist).
  Widget _pinTile(L l, organize.LibraryPin pin) {
    final theme = Theme.of(context);
    final Widget leading = switch (pin.kind) {
      organize.PinKind.artist => ClipOval(child: Cover(coverId: pin.coverArtId, size: 48, radius: 0)),
      organize.PinKind.smart => _IconBox(
        icon: Icons.auto_awesome,
        background: theme.colorScheme.surfaceContainerHighest,
        foreground: theme.colorScheme.primary,
      ),
      _ => Cover(coverId: pin.coverArtId, size: 48),
    };
    final kindName = switch (pin.kind) {
      organize.PinKind.playlist => l.playlistActions,
      organize.PinKind.smart => l.libChipSmart,
      organize.PinKind.album => l.pinKindAlbum,
      organize.PinKind.artist => l.pinKindArtist,
    };
    return _CollectionTile(
      leading: leading,
      title: pin.name,
      subtitle: kindName,
      pinned: true,
      onTap: () => _openPin(l, pin),
      onLongPress: () => _pinMenu(l, pin),
    );
  }

  /// Abschnitt „Angepinnt“ ganz oben, mit Knopf zum Umsortieren.
  List<Widget> _pinnedSection(L l) {
    final pins = [for (final p in _app.pins.pins) if (_matches(p.name)) p];
    if (pins.isEmpty) return const [];
    return [
      SliverToBoxAdapter(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 4, 0),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  l.pinned,
                  style: Theme.of(context).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.bold),
                ),
              ),
              if (_app.pins.pins.length > 1)
                IconButton(
                  tooltip: l.reorderPins,
                  icon: const Icon(Icons.swap_vert),
                  onPressed: () => _push(const _PinOrderScreen()),
                ),
            ],
          ),
        ),
      ),
      _fixedList(pins.length, (i) => _pinTile(l, pins[i])),
    ];
  }

  /// Playlists samt Ordnern: erst die Ordner, dann die Playlists, die in
  /// keinem Ordner liegen (angepinnte zuerst).
  List<Widget> _playlistSlivers(L l, List<Playlist> all, List<organize.PlaylistFolder> folders) {
    final inFolder = {for (final f in folders) ...f.playlistIds};
    final shownFolders = [for (final f in folders) if (_matches(f.name)) f];
    final loose = pinnedFirst(
      [for (final p in all) if (!inFolder.contains(p.id) && _matches(p.name)) p],
      (p) => _app.pins.isPinned(organize.PinKind.playlist, p.id),
    );
    return [
      if (shownFolders.isNotEmpty)
        _fixedList(
          shownFolders.length,
          (i) => FolderRow(
            key: ValueKey('folder:${shownFolders[i].id}'),
            folder: shownFolders[i],
            onTap: () => _openFolder(shownFolders[i], all),
            onChanged: _reload,
          ),
        ),
      if (loose.isNotEmpty) _fixedList(loose.length, (i) => _playlistTile(l, loose[i])),
    ];
  }

  /// Zum Filterfeld passende Radiosender.
  List<Station> get _matchingStations => [
    for (final s in _app.stations.stations) if (_matches(s.name)) s,
  ];

  Widget _stationList(List<Station> stations) => _fixedList(
    stations.length,
    (i) => StationRow(key: ValueKey('station:${stations[i].id}'), station: stations[i]),
  );

  /// Chip "Radiosender". Offline bleiben die Sender sichtbar, aber ausgegraut.
  Widget _buildStations(L l) {
    if (!_app.stations.visible) return _buildLoading(l);
    final stations = _matchingStations;
    if (stations.isEmpty) {
      return _emptyScroll(EmptyHint(icon: Icons.search_off, text: l.libNoMatches));
    }
    return _scroll([_stationList(stations)]);
  }

  /// Übersicht ohne Chip: Angepinnt, Lieblingssongs, Smart, Playlists,
  /// Radiosender, Alben.
  Widget _buildOverview(L l, _Overview o, bool offline) {
    final slivers = <Widget>[..._pinnedSection(l)];

    if (!offline && _matches(l.likedSongs)) slivers.add(_likedTile(l));

    final smartPart = o.smartLists;
    if (smartPart != null) {
      final items = [for (final p in smartPart.data ?? <smart.SmartPlaylist>[]) if (_matches(p.name)) p];
      if (smartPart.error != null) {
        slivers.add(_sectionHeader(l.smartPlaylists));
        slivers.add(_inlineError(smartPart.error!));
      } else if (items.isNotEmpty) {
        slivers.add(_sectionHeader(l.smartPlaylists));
        slivers.add(_fixedList(items.length, (i) => _smartTile(items[i])));
      }
    }

    final plPart = o.playlists;
    if (plPart != null) {
      if (plPart.error != null) {
        slivers.add(_sectionHeader(l.playlists));
        slivers.add(_inlineError(plPart.error!));
      } else {
        final playlistSlivers = _playlistSlivers(l, plPart.data ?? const [], o.folders);
        if (playlistSlivers.isNotEmpty) {
          slivers.add(_sectionHeader(l.playlists));
          slivers.addAll(playlistSlivers);
        }
      }
    }

    final stations = _app.stations.visible ? _matchingStations : const <Station>[];
    if (stations.isNotEmpty) {
      slivers.add(_sectionHeader(l.stationsTitle));
      slivers.add(_stationList(stations));
    }

    final albumPart = o.albums;
    final albums = [for (final a in albumPart.data ?? <Album>[]) if (_matches(a.name)) a];
    if (albumPart.error != null) {
      slivers.add(_sectionHeader(l.albums));
      slivers.add(_inlineError(albumPart.error!));
    } else if (albums.isNotEmpty) {
      slivers.add(_sectionHeader(l.albums));
      slivers.add(_fixedList(albums.length, (i) => AlbumRow(key: ValueKey(albums[i].id), album: albums[i])));
    }

    if (slivers.isEmpty) {
      return _emptyScroll(_noMatchOr(l, offline ? _offlineHint(l) : _emptyAlbumsHint(l, false)));
    }
    return _scroll(slivers);
  }

  /// Bei aktivem Filter ohne Treffer "Keine Treffer", sonst der Hinweis.
  Widget _noMatchOr(L l, Widget fallback) => _query.isNotEmpty
      ? EmptyHint(icon: Icons.search_off, text: l.libNoMatches)
      : fallback;

  Widget _emptyAlbumsHint(L l, bool offline) => EmptyHint(
    icon: Icons.album_outlined,
    text: l.libNoAlbums,
    detail: offline ? l.libOfflineEmptyDetail : l.libNoAlbumsDetail,
  );

  Widget _buildAlbums(L l, List<Album> all, bool offline) {
    final albums = pinnedFirst(
      [for (final a in all) if (_matches(a.name)) a],
      (a) => _app.pins.isPinned(organize.PinKind.album, a.id),
    );
    if (albums.isEmpty) {
      return _emptyScroll(
        _noMatchOr(
          l,
          offline
              ? EmptyHint(
                  icon: Icons.cloud_off_outlined,
                  text: l.libNoAlbums,
                  detail: l.libOfflineEmptyDetail,
                  action: FilledButton.icon(
                    icon: const Icon(Icons.download_done),
                    label: Text(l.libGoToDownloads),
                    onPressed: () => _setFilter('downloaded'),
                  ),
                )
              : _emptyAlbumsHint(l, false),
        ),
      );
    }
    if (!_isGrid) {
      return _scroll([
        _fixedList(albums.length, (i) => AlbumRow(key: ValueKey(albums[i].id), album: albums[i])),
      ]);
    }
    // Raster: zwei Spalten. Die Cover-Größe folgt der Breite, damit es auf
    // jedem Gerät ohne Rand-Rest aufgeht.
    final textHeight = MediaQuery.textScalerOf(context).scale(44);
    return _scroll([
      SliverPadding(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
        sliver: SliverLayoutBuilder(
          builder: (context, constraints) {
            const gap = 12.0;
            final size = (constraints.crossAxisExtent - gap) / 2;
            return SliverGrid(
              gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                crossAxisCount: 2,
                mainAxisSpacing: gap,
                crossAxisSpacing: gap,
                // Cover + Abstand + zwei Textzeilen (mit Schriftgröße-Faktor).
                mainAxisExtent: size + 6 + textHeight,
              ),
              delegate: SliverChildBuilderDelegate(
                (_, i) => AlbumCard(key: ValueKey(albums[i].id), album: albums[i], size: size),
                childCount: albums.length,
              ),
            );
          },
        ),
      ),
    ]);
  }

  Widget _buildArtists(L l, List<Artist> all, bool offline) {
    final artists = pinnedFirst(
      [for (final a in all) if (_matches(a.name)) a]
        ..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase())),
      (a) => _app.pins.isPinned(organize.PinKind.artist, a.id),
    );
    if (artists.isEmpty) {
      return _emptyScroll(
        _noMatchOr(
          l,
          EmptyHint(
            icon: Icons.person_outline,
            text: l.libNoArtists,
            detail: offline ? l.libOfflineEmptyDetail : l.libNoAlbumsDetail,
          ),
        ),
      );
    }
    return _scroll([
      _fixedList(
        artists.length,
        (i) => ArtistRow(
          key: ValueKey(artists[i].id),
          artist: artists[i],
          subtitle: l.libAlbumCount(artists[i].albumCount ?? 0),
        ),
      ),
    ]);
  }

  Widget _buildPlaylists(L l, _PlaylistData data) {
    final all = [...data.playlists]..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    final slivers = _playlistSlivers(l, all, data.folders);
    if (slivers.isEmpty) {
      return _emptyScroll(
        _noMatchOr(
          l,
          EmptyHint(
            icon: Icons.queue_music,
            text: l.libNoPlaylists,
            detail: l.libNoPlaylistsDetail,
            action: FilledButton.icon(
              icon: const Icon(Icons.add),
              label: Text(l.libNewPlaylistTooltip),
              onPressed: _newPlaylist,
            ),
          ),
        ),
      );
    }
    return _scroll(slivers);
  }

  Widget _buildFavorites(L l, Starred s) {
    final albums = [for (final a in s.albums) if (_matches(a.name)) a];
    final artists = [for (final a in s.artists) if (_matches(a.name)) a];
    final showLiked = _matches(l.likedSongs);
    if (!showLiked && albums.isEmpty && artists.isEmpty) {
      return _emptyScroll(EmptyHint(icon: Icons.search_off, text: l.libNoMatches));
    }
    final slivers = <Widget>[
      if (showLiked) _likedTile(l),
      if (albums.isNotEmpty) ...[
        _sectionHeader(l.albums),
        _fixedList(albums.length, (i) => AlbumRow(key: ValueKey(albums[i].id), album: albums[i])),
      ],
      if (artists.isNotEmpty) ...[
        _sectionHeader(l.artists),
        _fixedList(
          artists.length,
          (i) => ArtistRow(
            key: ValueKey(artists[i].id),
            artist: artists[i],
            subtitle: l.libAlbumCount(artists[i].albumCount ?? 0),
          ),
        ),
      ],
    ];
    return _scroll(slivers);
  }

  /// Heruntergeladene Titel. Hört auf `downloads`, damit neue Downloads und
  /// Löschungen sofort sichtbar sind (ohne Neuladen und ohne Timer).
  Widget _buildDownloaded(L l) {
    final downloads = _app.downloads;
    return ListenableBuilder(
      listenable: downloads,
      builder: (context, _) {
        final all = downloads.tracks;
        if (all.isEmpty) {
          return EmptyHint(
            icon: Icons.download_for_offline_outlined,
            text: l.libNoDownloads,
            detail: l.libNoDownloadsDetail,
          );
        }
        final tracks = [for (final t in all) if (_matches(t.title)) t];
        return CustomScrollView(
          slivers: [
            SliverToBoxAdapter(
              child: ListTile(
                leading: const Icon(Icons.sd_storage_outlined),
                title: Text(l.libStorageUsed(formatBytes(downloads.totalBytes))),
                trailing: TextButton(
                  onPressed: () => _push(const DownloadsScreen()),
                  child: Text(l.manageDownloads),
                ),
              ),
            ),
            if (tracks.isEmpty)
              SliverFillRemaining(
                hasScrollBody: false,
                child: EmptyHint(icon: Icons.search_off, text: l.libNoMatches),
              )
            else
              _fixedList(
                tracks.length,
                (i) => TrackTile(
                  key: ValueKey(tracks[i].id),
                  track: tracks[i],
                  // Spielt die (ggf. gefilterte) Liste ab diesem Titel weiter.
                  onTap: () => _app.player.playContext(tracks, i, name: l.downloads),
                ),
                extent: kTrackRowHeight,
              ),
            const SliverToBoxAdapter(child: SizedBox(height: 16)),
          ],
        );
      },
    );
  }
}

/// Quadratisches Symbol (48 x 48) für Zeilen ohne Cover, z. B. das Herz bei
/// "Lieblingssongs" in der Akzentfarbe.
class _IconBox extends StatelessWidget {
  const _IconBox({required this.icon, required this.background, required this.foreground});

  final IconData icon;
  final Color background;
  final Color foreground;

  @override
  Widget build(BuildContext context) => Container(
    width: 48,
    height: 48,
    decoration: BoxDecoration(color: background, borderRadius: BorderRadius.circular(6)),
    child: Icon(icon, color: foreground),
  );
}

/// Einfache Listenzeile mit fester Höhe: links [leading], Name, optional
/// zweite Zeile. Gleiche Maße wie `AlbumRow`, damit die Liste ruhig aussieht.
class _CollectionTile extends StatelessWidget {
  const _CollectionTile({
    required this.leading,
    required this.title,
    required this.onTap,
    this.subtitle,
    this.onLongPress,
    this.pinned = false,
  });

  final Widget leading;
  final String title;
  final String? subtitle;
  final VoidCallback onTap;
  final VoidCallback? onLongPress;

  /// Zeigt eine Stecknadel vor der zweiten Zeile.
  final bool pinned;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return InkWell(
      onTap: onTap,
      onLongPress: onLongPress,
      child: SizedBox(
        height: kCollectionRowHeight,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Row(
            children: [
              leading,
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.bodyLarge,
                    ),
                    if (subtitle != null) ...[
                      const SizedBox(height: 2),
                      Row(
                        children: [
                          if (pinned)
                            Padding(
                              padding: const EdgeInsets.only(right: 4),
                              child: Icon(Icons.push_pin, size: 13, color: theme.colorScheme.primary),
                            ),
                          Expanded(
                            child: Text(
                              subtitle!,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.bodyMedium?.copyWith(color: theme.hintColor),
                            ),
                          ),
                        ],
                      ),
                    ],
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

/// Reihenfolge der angepinnten Einträge ändern (per Ziehen).
///
/// Die Anzeige springt sofort um; gespeichert wird in der App-Datenbank
/// (Tabelle `library_pins`).
class _PinOrderScreen extends StatelessWidget {
  const _PinOrderScreen();

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final pins = AppState.instance.pins;
    return Scaffold(
      appBar: AppBar(title: Text(l.reorderPins)),
      body: ListenableBuilder(
        listenable: pins,
        builder: (context, _) {
          final list = pins.pins;
          return ReorderableListView.builder(
            itemCount: list.length,
            // Eigene Griffe rechts (48 px); langes Drücken irgendwo geht auch.
            buildDefaultDragHandles: false,
            onReorder: (from, to) {
              final next = [...list];
              final item = next.removeAt(from);
              next.insert(to > from ? to - 1 : to, item);
              pins.reorder(next).catchError((_) {});
            },
            itemBuilder: (context, i) {
              final p = list[i];
              return ListTile(
                key: ValueKey('${p.kind.name}:${p.id}'),
                leading: p.kind == organize.PinKind.artist
                    ? ClipOval(child: Cover(coverId: p.coverArtId, size: 40, radius: 0))
                    : Cover(coverId: p.coverArtId, size: 40),
                title: Text(p.name, maxLines: 1, overflow: TextOverflow.ellipsis),
                trailing: ReorderableDragStartListener(
                  index: i,
                  child: const SizedBox(width: 48, height: 48, child: Icon(Icons.drag_handle)),
                ),
              );
            },
          );
        },
      ),
    );
  }
}

/// Dialog "Neue Playlist": fragt den Namen ab und gibt ihn zurück.
///
/// Eigene Klasse, damit der Textcontroller sauber mit dem Dialog entsorgt
/// wird (sonst Speicherleck beim Schließen).
class _NameDialog extends StatefulWidget {
  const _NameDialog();

  @override
  State<_NameDialog> createState() => _NameDialogState();
}

class _NameDialogState extends State<_NameDialog> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() => Navigator.of(context).pop(_controller.text.trim());

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    return AlertDialog(
      title: Text(l.newPlaylist),
      content: TextField(
        controller: _controller,
        autofocus: true,
        textInputAction: TextInputAction.done,
        onSubmitted: (_) => _submit(),
        decoration: InputDecoration(hintText: l.playlistName),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(l.cancel)),
        FilledButton(onPressed: _submit, child: Text(l.create)),
      ],
    );
  }
}
