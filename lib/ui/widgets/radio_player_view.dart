/// Anzeige eines laufenden Radiosenders (Roadmap Punkt 2b): der Inhalt des
/// Vollbild-Players und die Variante für die schmale Leiste.
///
/// Bewusst OHNE Fortschrittsbalken, Titelsprünge, Herz oder Warteschlange:
/// Live hat keine Länge und keine Position. Dafür gibt es "Radio beenden",
/// das die vorherige Warteschlange zurückholt (pausiert). Es läuft hier auch
/// kein Takt wie beim Fortschrittsbalken – gezeichnet wird nur bei Ereignissen.
library;

import 'package:flutter/material.dart';

import '../../app_state.dart';
import '../../l10n.dart';
import '../../l10n/player_l10n.dart';
import '../../l10n/stations_l10n.dart';
import '../../src/rust/api/stations.dart' as rust;
import '../screens/equalizer_screen.dart';

/// Zweite Zeile unter dem Sendernamen: Fehler, Verbindungsaufbau, Titel aus
/// dem Stream oder schlicht "Live".
String _statusLine(L l) {
  final state = AppState.instance.player.state;
  if (state.hasError) return l.stationError;
  if (state.isBuffering) return l.stationConnecting;
  return state.streamTitle ?? l.stationLive;
}

/// Inhalt des Vollbild-Players, solange ein Sender im Player liegt.
class RadioPlayerView extends StatelessWidget {
  const RadioPlayerView({super.key, required this.onSleepTimer});

  /// Öffnet das Sleep-Timer-Blatt des Players.
  final VoidCallback onSleepTimer;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final app = AppState.instance;
    final player = app.player;
    final station = player.live;
    if (station == null) return const SizedBox.shrink();
    final playing = player.state.isPlaying;

    return Column(
      children: [
        Row(
          children: [
            IconButton(
              tooltip: l.closePlayer,
              onPressed: () => Navigator.of(context).pop(),
              icon: const Icon(Icons.keyboard_arrow_down, size: 32),
            ),
            Expanded(
              child: Text(
                l.stationsTitle,
                textAlign: TextAlign.center,
                style: theme.textTheme.labelLarge,
              ),
            ),
            // Platzhalter, damit die Überschrift mittig steht.
            const SizedBox(width: 48),
          ],
        ),
        Expanded(
          child: LayoutBuilder(
            // Scrollbar, falls der Platz nicht reicht (Querformat).
            builder: (context, box) => SingleChildScrollView(
              child: ConstrainedBox(
                constraints: BoxConstraints(minHeight: box.maxHeight),
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      Container(
                        width: 180,
                        height: 180,
                        decoration: BoxDecoration(
                          color: scheme.surfaceContainerHighest,
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Icon(Icons.radio, size: 96, color: scheme.primary),
                      ),
                      const SizedBox(height: 24),
                      Text(
                        station.name,
                        textAlign: TextAlign.center,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.titleLarge?.copyWith(fontWeight: FontWeight.bold),
                      ),
                      const SizedBox(height: 8),
                      Text(
                        _statusLine(l),
                        textAlign: TextAlign.center,
                        maxLines: 3,
                        overflow: TextOverflow.ellipsis,
                        style: theme.textTheme.bodyLarge?.copyWith(
                          color: player.state.hasError ? scheme.error : scheme.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(height: 4),
                      ListenableBuilder(
                        listenable: app.stations,
                        builder: (context, _) {
                          final secs = app.stations.listenedSecs(station.id);
                          return Text(
                            secs > 0
                                ? l.stationListened(rust.formatListenTime(secs: secs))
                                : '',
                            style: theme.textTheme.bodySmall,
                          );
                        },
                      ),
                      const SizedBox(height: 24),
                      Material(
                        color: scheme.onSurface,
                        shape: const CircleBorder(),
                        child: IconButton(
                          tooltip: playing ? l.pause : l.play,
                          onPressed: player.togglePlay,
                          color: scheme.surface,
                          iconSize: 40,
                          constraints: const BoxConstraints.tightFor(width: 68, height: 68),
                          icon: Icon(playing ? Icons.pause : Icons.play_arrow),
                        ),
                      ),
                      const SizedBox(height: 24),
                      OutlinedButton.icon(
                        icon: const Icon(Icons.stop),
                        label: Text(l.stationStop),
                        onPressed: () {
                          Navigator.of(context).pop();
                          player.stopStation();
                        },
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(24, 0, 24, 8),
          child: Row(
            children: [
              IconButton(
                tooltip: l.sleepTimer,
                onPressed: onSleepTimer,
                icon: const Icon(Icons.bedtime_outlined),
                color: player.sleepTimerActive ? scheme.primary : null,
              ),
              const Spacer(),
              IconButton(
                tooltip: l.soundMenu,
                onPressed: () => Navigator.of(context).push(
                  MaterialPageRoute(builder: (_) => const EqualizerScreen()),
                ),
                icon: const Icon(Icons.equalizer),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

/// Die schmale Leiste über der Navigation, solange ein Sender im Player liegt.
class RadioMiniBar extends StatelessWidget {
  const RadioMiniBar({super.key, required this.onOpen});

  /// Öffnet den Vollbild-Player.
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final l = L.of(context);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final player = AppState.instance.player;
    final station = player.live;
    if (station == null) return const SizedBox.shrink();
    final playing = player.state.isPlaying;

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onOpen,
      onVerticalDragEnd: (d) {
        if ((d.primaryVelocity ?? 0) <= -250) onOpen();
      },
      child: Container(
        margin: const EdgeInsets.fromLTRB(8, 0, 8, 4),
        padding: const EdgeInsets.fromLTRB(8, 6, 4, 6),
        decoration: BoxDecoration(
          color: scheme.surfaceContainer,
          borderRadius: BorderRadius.circular(8),
        ),
        child: Row(
          children: [
            SizedBox.square(dimension: 40, child: Icon(Icons.radio, color: scheme.primary)),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    station.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.bodyMedium?.copyWith(
                      fontWeight: FontWeight.w600,
                      color: scheme.onSurface,
                    ),
                  ),
                  Text(
                    _statusLine(l),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            ),
            IconButton(
              tooltip: l.stationStop,
              onPressed: player.stopStation,
              icon: const Icon(Icons.close),
            ),
            SizedBox(
              width: 48,
              height: 48,
              child: IconButton(
                tooltip: playing ? l.pause : l.play,
                onPressed: player.togglePlay,
                iconSize: 30,
                icon: Icon(playing ? Icons.pause : Icons.play_arrow),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
