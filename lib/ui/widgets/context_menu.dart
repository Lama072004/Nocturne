import 'package:flutter/material.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/edit_l10n.dart';
import '../../l10n/radio_l10n.dart';
import '../../src/rust/api/edits.dart' as edits;
import '../../src/rust/api/models.dart';
import '../../src/rust/api/organize.dart' show PinKind;
import '../../src/rust/api/settings.dart';
import '../actions.dart';
import '../radio.dart';
import 'cover.dart';
import 'star_rating.dart';
import 'swipe_row.dart';

/// Kontextmenü als Blatt von unten, wie bei Spotify (Drei-Punkte-Menü oder
/// langes Drücken auf eine Zeile).
///
/// WARUM zusätzlich zu den Wischgesten?
/// Wischgesten sind schnell, aber unsichtbar: Wer sie nicht kennt, findet
/// die Aktionen nie. Das Menü zeigt ALLE Aktionen mit Namen. So ist die App
/// auch ohne Erklärung bedienbar, und die Gesten bleiben die Abkürzung für
/// Geübte.
///
/// Die Aktionen selbst laufen über [runSwipeAction] – dieselbe Stelle wie
/// bei den Gesten. Eine Aktion verhält sich also immer gleich, egal wie sie
/// ausgelöst wurde. Unter der Kopfzeile stehen, wo der Server es kann, die
/// Sterne zum Bewerten (ein Tipp statt eines Umwegs über ein zweites Blatt).

/// Zusätzlicher Menüeintrag, den eine Seite mitgibt (z. B. „Aus Playlist
/// entfernen“ in der eigenen Playlist).
class TrackMenuExtra {
  const TrackMenuExtra({required this.icon, required this.label, required this.onTap});

  final IconData icon;
  final String label;
  final VoidCallback onTap;
}

/// Ein Eintrag des Menüs: Symbol, Text, was beim Tippen passiert.
typedef _Entry = (IconData icon, String label, VoidCallback onTap);

/// Kopfzeile des Menüs: Cover, Titel, Untertitel.
class _MenuHeader extends StatelessWidget {
  const _MenuHeader({required this.coverId, required this.title, this.subtitle, this.round = false});

  final String? coverId;
  final String title;
  final String? subtitle;

  /// Rund = Künstler (wie in den Listen).
  final bool round;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
      child: Row(
        children: [
          if (round)
            ClipOval(child: Cover(coverId: coverId, size: 52, radius: 0))
          else
            Cover(coverId: coverId, size: 52),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                ),
                if (subtitle != null)
                  Text(
                    subtitle!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.bodyMedium?.copyWith(color: theme.hintColor),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Kann der angemeldete Server diese Art bewerten?
bool canRate(StarKind kind) {
  final caps = edits.serverCapabilities();
  return switch (kind) {
    StarKind.track => caps.rateTracks,
    StarKind.album => caps.rateAlbums,
    StarKind.artist => caps.rateArtists,
  };
}

/// Öffnet das Menü für einen einzelnen Titel.
///
/// [queueIndex] ist gesetzt, wenn das Menü aus der Warteschlange kommt; dann
/// gibt es zusätzlich "Aus Warteschlange entfernen". [extras] hängt die
/// aufrufende Seite an (z. B. „Auswählen“, „Aus Playlist entfernen“).
Future<void> showTrackMenu(
  BuildContext context,
  Track track, {
  int? queueIndex,
  List<TrackMenuExtra>? extras,
}) {
  final l = L.of(context);
  final app = AppState.instance;
  final starred = app.favorites.isTrackStarred(track);
  final downloaded = app.downloads.isKnown(track.id);

  void run(SwipeAction action) => runSwipeAction(
    context,
    action,
    tracks: () async => [track],
    queueIndex: queueIndex,
    favorite: (kind: StarKind.track, id: track.id, starred: starred),
  );

  // Reihenfolge wie bei Spotify: das Häufigste zuerst.
  final entries = <_Entry>[
    (Icons.queue_music, l.swipeActionName(SwipeAction.addToQueue), () => run(SwipeAction.addToQueue)),
    (
      starred ? Icons.favorite : Icons.favorite_border,
      starred ? l.removeFavorite : l.addFavorite,
      () => run(SwipeAction.toggleFavorite),
    ),
    (Icons.playlist_add, l.addToPlaylistTitle, () => run(SwipeAction.addToPlaylist)),
    // Radio: 20 ähnliche Titel als neue Warteschlange (Roadmap Punkt 2).
    // Immer sichtbar: Ohne Server-Ähnlichkeit (Plex, offline) kommt
    // benannter Ersatz, siehe startRadio.
    (
      Icons.radio_outlined,
      l.radio,
      () => startRadio(context, kind: RadioSeedKind.track, id: track.id, name: track.title, seed: track),
    ),
    if (!downloaded)
      (Icons.download_outlined, l.swipeActionName(SwipeAction.download), () => run(SwipeAction.download)),
    if (track.albumId != null)
      (Icons.album_outlined, l.swipeActionName(SwipeAction.goToAlbum), () => run(SwipeAction.goToAlbum)),
    if (track.artistId != null)
      (Icons.person_outline, l.swipeActionName(SwipeAction.goToArtist), () => run(SwipeAction.goToArtist)),
    if (queueIndex != null)
      (Icons.remove_circle_outline, l.removeFromQueueAction, () => run(SwipeAction.removeFromQueue)),
    for (final e in extras ?? const <TrackMenuExtra>[]) (e.icon, e.label, e.onTap),
  ];

  return _showMenu(
    context,
    header: _MenuHeader(coverId: track.coverArtId, title: track.title, subtitle: track.artist),
    rating: canRate(StarKind.track) ? (kind: StarKind.track, id: track.id, fromServer: track.userRating) : null,
    entries: entries,
  );
}

/// Öffnet das Menü für ein Album (alle Titel auf einmal).
Future<void> showAlbumMenu(
  BuildContext context,
  Album album,
  Future<List<Track>> Function() tracks,
) {
  final l = L.of(context);
  final app = AppState.instance;
  final starred = app.favorites.isStarred(StarKind.album, album.id, album.starred);
  final pinned = app.pins.isPinned(PinKind.album, album.id);

  void run(SwipeAction action) => runSwipeAction(
    context,
    action,
    tracks: tracks,
    favorite: (kind: StarKind.album, id: album.id, starred: starred),
    pin: (kind: PinKind.album, id: album.id, name: album.name, coverArtId: album.coverArtId),
  );

  return _showMenu(
    context,
    header: _MenuHeader(coverId: album.coverArtId, title: album.name, subtitle: album.artist),
    rating: canRate(StarKind.album) ? (kind: StarKind.album, id: album.id, fromServer: album.userRating) : null,
    entries: [
      (Icons.queue_music, l.swipeActionName(SwipeAction.addToQueue), () => run(SwipeAction.addToQueue)),
      (
        starred ? Icons.favorite : Icons.favorite_border,
        starred ? l.removeFavorite : l.addFavorite,
        () => run(SwipeAction.toggleFavorite),
      ),
      (pinned ? Icons.push_pin : Icons.push_pin_outlined, pinned ? l.unpin : l.pin, () => run(SwipeAction.togglePin)),
      (Icons.download_outlined, l.swipeActionName(SwipeAction.download), () => run(SwipeAction.download)),
      (Icons.playlist_add, l.addToPlaylistTitle, () => run(SwipeAction.addToPlaylist)),
      (
        Icons.radio_outlined,
        l.radio,
        () => startRadio(context, kind: RadioSeedKind.album, id: album.id, name: album.name),
      ),
      if (album.artistId != null)
        (Icons.person_outline, l.swipeActionName(SwipeAction.goToArtist), () => run(SwipeAction.goToArtist)),
    ],
  );
}

/// Menü für einen Künstler: Favorit, Anpinnen, Bewerten, Radio.
///
/// Absichtlich ohne „Zur Warteschlange“/„Herunterladen“: Dafür müssten alle
/// Alben des Künstlers geladen werden – das bleibt der Künstlerseite
/// vorbehalten, wo man sieht, was man bekommt.
Future<void> showArtistMenu(BuildContext context, Artist artist) {
  final l = L.of(context);
  final app = AppState.instance;
  final starred = app.favorites.isStarred(StarKind.artist, artist.id, artist.starred);
  final pinned = app.pins.isPinned(PinKind.artist, artist.id);

  void run(SwipeAction action) => runSwipeAction(
    context,
    action,
    tracks: () async => const <Track>[],
    favorite: (kind: StarKind.artist, id: artist.id, starred: starred),
    pin: (kind: PinKind.artist, id: artist.id, name: artist.name, coverArtId: artist.coverArtId),
  );

  return _showMenu(
    context,
    header: _MenuHeader(coverId: artist.coverArtId, title: artist.name, round: true),
    rating: canRate(StarKind.artist) ? (kind: StarKind.artist, id: artist.id, fromServer: artist.userRating) : null,
    entries: [
      (
        starred ? Icons.favorite : Icons.favorite_border,
        starred ? l.removeFavorite : l.addFavorite,
        () => run(SwipeAction.toggleFavorite),
      ),
      (pinned ? Icons.push_pin : Icons.push_pin_outlined, pinned ? l.unpin : l.pin, () => run(SwipeAction.togglePin)),
      (
        Icons.radio_outlined,
        l.radio,
        () => startRadio(context, kind: RadioSeedKind.artist, id: artist.id, name: artist.name),
      ),
    ],
  );
}

/// Allgemeines Menü mit eigener Kopfzeile und frei gewählten Einträgen
/// (z. B. für Playlists in der Bibliothek).
Future<void> showSimpleMenu(
  BuildContext context, {
  required String title,
  String? subtitle,
  String? coverId,
  required List<TrackMenuExtra> entries,
}) => _showMenu(
  context,
  header: _MenuHeader(coverId: coverId, title: title, subtitle: subtitle),
  entries: [for (final e in entries) (e.icon, e.label, e.onTap)],
);

Future<void> _showMenu(
  BuildContext context, {
  required Widget header,
  required List<_Entry> entries,
  ({StarKind kind, String id, int? fromServer})? rating,
}) {
  final ratings = AppState.instance.ratings;
  return showModalBottomSheet<void>(
    context: context,
    // Über Tab-Leiste und Mini-Player legen.
    useRootNavigator: true,
    showDragHandle: true,
    isScrollControlled: true,
    builder: (sheetContext) => SafeArea(
      child: ListView(
        shrinkWrap: true,
        children: [
          header,
          if (rating != null)
            // Sterne direkt im Menü: ein Tipp bewertet, das Menü bleibt offen,
            // damit man sieht, was gesetzt wurde.
            Center(
              child: ListenableBuilder(
                listenable: ratings,
                builder: (_, _) => StarRating(
                  value: ratings.rating(rating.kind, rating.id, rating.fromServer),
                  onChanged: (v) => rateWithFeedback(context, rating.kind, rating.id, v),
                ),
              ),
            ),
          const Divider(height: 1),
          for (final (icon, label, onTap) in entries)
            ListTile(
              leading: Icon(icon),
              title: Text(label),
              onTap: () {
                // Erst das Blatt schließen, dann die Aktion ausführen: Die
                // Aktion braucht den Context der Seite darunter (für
                // Navigation und Hinweise), nicht den des Blatts.
                Navigator.of(sheetContext).pop();
                onTap();
              },
            ),
          const SizedBox(height: 8),
        ],
      ),
    ),
  );
}

/// Drei-Punkte-Knopf für Zeilen. Eigene Klasse, damit er überall gleich
/// aussieht und gleich groß ist (48 px Touch-Ziel).
class MoreButton extends StatelessWidget {
  const MoreButton({super.key, required this.onPressed});

  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => IconButton(
        tooltip: L.of(context).moreOptions,
        icon: const Icon(Icons.more_vert),
        onPressed: onPressed,
      );
}

/// Nur damit die Icon-Zuordnung der Wischgesten an EINER Stelle bleibt und
/// hier wiederverwendet werden kann.
IconData iconForAction(SwipeAction action) => swipeActionIcon(action);
