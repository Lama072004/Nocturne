import '../l10n.dart';

/// Texte für den Wachstums-Graphen der Bibliothek (Roadmap Punkt 6) und den
/// Startseiten-Abschnitt „Lange nicht gehört“ (Roadmap Punkt 8).
///
/// Eigene Datei als Erweiterung von [L], wie die anderen Bereiche.
extension InsightsL10n on L {
  // ---- Wachstum der Bibliothek ----
  String get growthTitle => t('Wachstum der Bibliothek', 'Library growth');
  String get growthSubtitle => t(
    'Wie deine Sammlung gewachsen ist',
    'How your collection has grown',
  );
  String get growthTracks => t('Titel', 'Tracks');
  String get growthAlbums => t('Alben', 'Albums');
  String get growthArtists => t('Künstler', 'Artists');
  String get growthYear => t('1 Jahr', '1 year');
  String get growthAll => t('Gesamt', 'All time');
  String get growthEmpty => t(
    'Noch keine Daten. Gleiche die Bibliothek ab, damit Nocturne weiß, wann '
        'etwas hinzugekommen ist.',
    'No data yet. Sync the library so Nocturne knows when things were added.',
  );
  String get growthNoDates => t(
    'Dein Server liefert kein Datum, wann etwas hinzugefügt wurde.',
    'Your server does not tell when items were added.',
  );
  String get growthSync => t('Bibliothek abgleichen', 'Sync library');
  String growthNow(int n) => t('$n heute', '$n today');
  String growthAdded(int n) => t('+$n im Zeitraum', '+$n in this period');
  String growthUndated(int n) =>
      t('$n ohne Datum (nicht im Graphen)', '$n without a date (not in the chart)');

  // ---- Lange nicht gehört ----
  String get forgottenTitle => t('Lange nicht gehört', 'Not heard in a while');
}
