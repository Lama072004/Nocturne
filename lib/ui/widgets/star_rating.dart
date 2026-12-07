import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/edit_l10n.dart';
import '../../src/rust/api/edits.dart' as edits;
import '../../src/rust/api/models.dart';

/// Fünf Sterne zum Ansehen und Antippen (Roadmap-Punkt 4).
///
/// Bedienung: Tippen auf einen Stern setzt diese Bewertung. Tippen auf den
/// Stern, der schon die aktuelle Bewertung ist, entfernt sie (0). WARUM so?
/// Ein eigener „Entfernen“-Knopf neben fünf Sternen wäre auf dem Handy eng;
/// „nochmal tippen = weg“ kennt man von vielen Apps.
///
/// Jeder Stern ist mindestens 40 px breit, mit Rand zusammen 48 px hoch –
/// genug Berührungsfläche. Für Bildschirmleser hat jeder Stern ein Label.
class StarRating extends StatelessWidget {
  const StarRating({
    super.key,
    required this.value,
    this.onChanged,
    this.size = 28,
    this.color,
  });

  /// Aktuelle Bewertung 0–5.
  final int value;

  /// `null` = nur anzeigen.
  final ValueChanged<int>? onChanged;
  final double size;
  final Color? color;

  /// Neuer Wert, wenn Stern [star] (1–5) angetippt wird.
  static int nextValue(int current, int star) => current == star ? 0 : star;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final active = color ?? Theme.of(context).colorScheme.primary;
    final idle = Theme.of(context).hintColor;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (var star = 1; star <= 5; star++)
          Semantics(
            button: onChanged != null,
            selected: star <= value,
            label: l.stars(star),
            child: InkResponse(
              radius: size,
              onTap: onChanged == null
                  ? null
                  : () {
                      HapticFeedback.selectionClick();
                      onChanged!(nextValue(value, star));
                    },
              child: SizedBox(
                width: size + 12,
                height: size + 20,
                child: Icon(
                  star <= value ? Icons.star_rounded : Icons.star_outline_rounded,
                  size: size,
                  color: star <= value ? active : idle,
                ),
              ),
            ),
          ),
      ],
    );
  }
}

/// Sterne, die selbst auf den `RatingStore` hören und beim Antippen
/// bewerten. Für Player, Album- und Künstlerseite.
class LiveStarRating extends StatelessWidget {
  const LiveStarRating({
    super.key,
    required this.kind,
    required this.id,
    required this.fromServer,
    this.size = 26,
  });

  final StarKind kind;
  final String id;
  final int? fromServer;
  final double size;

  @override
  Widget build(BuildContext context) {
    final ratings = AppState.instance.ratings;
    return ListenableBuilder(
      listenable: ratings,
      builder: (context, _) => StarRating(
        value: ratings.rating(kind, id, fromServer),
        size: size,
        onChanged: (v) => rateWithFeedback(context, kind, id, v),
      ),
    );
  }
}

/// Bewertet und zeigt danach einen kurzen Hinweis (gesetzt, vorgemerkt
/// oder Fehler). Eine Stelle für alle Aufrufer, damit sich Bewerten überall
/// gleich anfühlt.
Future<void> rateWithFeedback(
  BuildContext context,
  StarKind kind,
  String id,
  int stars,
) async {
  final l = L.of(context);
  final messenger = ScaffoldMessenger.of(context);
  final app = AppState.instance;
  void toast(String text) => messenger
    ..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(
        content: Text(text),
        duration: const Duration(milliseconds: 1600),
        behavior: SnackBarBehavior.floating,
      ),
    );
  try {
    await app.ratings.rate(kind, id, stars);
    if (app.ratings.lastQueued) {
      toast(l.queuedForLater);
    } else if (stars == 5 && edits.serverCapabilities().ratingIsFavorite) {
      // Plex: 5 Sterne = Favorit. Lieber einmal sagen als überraschen.
      toast('${l.ratedStars(stars)} · ${l.plexRatingHint}');
    } else {
      toast(l.ratedStars(stars));
    }
  } catch (e) {
    toast('$e');
  }
}

/// Blatt von unten mit großen Sternen (für Wischgeste und Menüs, wo kein
/// Platz für eine Sternreihe ist).
Future<void> showRatingSheet(
  BuildContext context, {
  required StarKind kind,
  required String id,
  required String title,
  int? fromServer,
}) {
  final l = L.of(context);
  final ratings = AppState.instance.ratings;
  return showModalBottomSheet<void>(
    context: context,
    useRootNavigator: true,
    showDragHandle: true,
    builder: (sheetContext) => SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(sheetContext).textTheme.titleMedium?.copyWith(
                fontWeight: FontWeight.bold,
              ),
            ),
            const SizedBox(height: 8),
            ListenableBuilder(
              listenable: ratings,
              builder: (_, _) {
                final current = ratings.rating(kind, id, fromServer);
                return Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    StarRating(
                      value: current,
                      size: 36,
                      onChanged: (v) {
                        // Blatt schließen, dann mit dem Context der Seite
                        // darunter bewerten (für den Hinweis).
                        Navigator.of(sheetContext).pop();
                        rateWithFeedback(context, kind, id, v);
                      },
                    ),
                    if (current > 0)
                      TextButton.icon(
                        icon: const Icon(Icons.star_border),
                        label: Text(l.removeRating),
                        onPressed: () {
                          Navigator.of(sheetContext).pop();
                          rateWithFeedback(context, kind, id, 0);
                        },
                      ),
                  ],
                );
              },
            ),
          ],
        ),
      ),
    ),
  );
}
