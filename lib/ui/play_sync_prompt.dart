import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../app_state.dart';
import '../l10n.dart';
import '../l10n/radio_l10n.dart';
import '../src/rust/api/play_sync.dart' as sync;

/// Fragt „Auf anderem Gerät weiterhören?“ (Roadmap Punkt 3).
///
/// Legt sich um die App-Hülle und prüft
///  - einmal beim Start und
///  - beim Zurückkehren in die App (Lebenszyklus „resumed“), aber nur, wenn
///    hier gerade NICHTS spielt – wer hier hört, will nicht unterbrochen
///    werden.
///
/// Es gibt KEINEN Zeitgeber (Akku). Ob überhaupt gefragt wird (Einstellung,
/// Server-Art, neuer Stand von einem ANDEREN Gerät, nicht schon abgelehnt),
/// entscheidet Rust (`core::play_sync::should_offer`). Übernommen wird nur
/// auf ausdrückliches „Weiterhören“; sonst bleibt alles, wie es ist.
class PlaySyncPrompt extends StatefulWidget {
  const PlaySyncPrompt({super.key, required this.child});

  final Widget child;

  @override
  State<PlaySyncPrompt> createState() => _PlaySyncPromptState();
}

class _PlaySyncPromptState extends State<PlaySyncPrompt>
    with WidgetsBindingObserver {
  /// Läuft gerade eine Prüfung oder ist der Dialog offen? Verhindert, dass
  /// Start und „resumed“ kurz hintereinander zwei Dialoge öffnen.
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    // Nach dem ersten Bild: Der Dialog braucht einen fertigen Navigator.
    WidgetsBinding.instance.addPostFrameCallback((_) => _check());
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) _check();
  }

  /// Gerätename an Rust geben (für den Client-Namen beim Speichern). Der
  /// Dienst setzt ihn ebenfalls; hier für den Fall, dass die Oberfläche
  /// zuerst fragt.
  static Future<void> _tellDeviceName() async {
    try {
      final name = await const MethodChannel(
        'musicplayer/system',
      ).invokeMethod<String>('deviceName');
      if (name != null) sync.playSyncSetDevice(name: name);
    } catch (_) {
      // Alter Android-Teil oder andere Plattform: Rust nimmt „Android“.
    }
  }

  Future<void> _check() async {
    final app = AppState.instance;
    if (_busy || app.player.state.isPlaying) return;
    _busy = true;
    try {
      await _tellDeviceName();
      final offer = await sync.playSyncCheck();
      if (offer == null) return;
      // WARUM hier „ablehnen“ statt still zurückkehren? Rust hält das Angebot
      // offen, bis ja/nein kommt, und speichert so lange NICHTS am Server
      // (sonst überschriebe dieses Gerät den angebotenen Stand). Ein nie
      // beantwortetes Angebot sperrte das Speichern für den ganzen Prozess.
      // Läuft hier inzwischen Musik, hat der Nutzer sich ohnehin entschieden.
      if (!mounted || app.player.state.isPlaying) {
        sync.playSyncDismiss();
        return;
      }
      final accept = await _ask(offer);
      if (!mounted) {
        sync.playSyncDismiss();
        return;
      }
      if (accept == true) {
        final ok = await app.player.adoptRemoteQueue();
        if (ok && mounted) {
          final l = L.of(context);
          ScaffoldMessenger.maybeOf(context)?.showSnackBar(
            SnackBar(
              content: Text(l.playSyncAdopted),
              behavior: SnackBarBehavior.floating,
            ),
          );
        }
      } else {
        // „Nein“ ODER Dialog weggetippt: Diesen Stand nicht erneut anbieten
        // (ein neuerer vom anderen Gerät kommt trotzdem wieder).
        sync.playSyncDismiss();
      }
    } catch (_) {
      // Netz/Server: Beim Öffnen der App keine Fehlermeldung – beim nächsten
      // Öffnen wird erneut geprüft.
    } finally {
      _busy = false;
    }
  }

  static String _time(int ms) {
    final s = ms ~/ 1000;
    final h = s ~/ 3600;
    final m = (s % 3600) ~/ 60;
    final sec = (s % 60).toString().padLeft(2, '0');
    return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:$sec' : '$m:$sec';
  }

  Future<bool?> _ask(sync.RemoteQueueOffer offer) {
    final l = L.of(context);
    final track = offer.track;
    final title = track == null
        ? '?'
        : [track.title, if (track.artist != null) track.artist!].join(' – ');
    return showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        icon: const Icon(Icons.devices_other),
        title: Text(l.playSyncTitle),
        content: Text(
          l.playSyncBody(
            l.playSyncFrom(offer.device),
            title,
            _time(offer.positionMs.toInt()),
            offer.trackCount,
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: Text(l.playSyncDecline),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(l.playSyncAccept),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
