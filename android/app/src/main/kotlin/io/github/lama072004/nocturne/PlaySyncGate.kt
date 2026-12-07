package io.github.lama072004.nocturne

/**
 * Entscheidet, ob der Dienst den Stand für „Auf anderem Gerät weiterhören“
 * am Server speichern darf (Review-Befund: Server-Warteschlange wurde ohne
 * echtes Hören überschrieben).
 *
 * Reine Rechnung ohne Android, damit sie auf dem PC getestet werden kann
 * (PlaySyncGateTest).
 *
 * WARUM überhaupt eine Sperre? Der Dienst speichert bei Pause, Titelwechsel,
 * Ende, onTaskRemoved und onDestroy. Ohne Sperre reichte schon: App öffnen
 * (Dart stellt die alte Warteschlange pausiert wieder her) und wieder
 * wegwischen – dann überschrieb dieses Gerät den NEUEREN Stand eines anderen
 * Geräts mit seinem alten, und Rust merkte sich „hier wurde gerade gehört“
 * (`play_sync.local_ms`), sodass das Angebot zum Weiterhören unterdrückt
 * wurde. Darum: Gespeichert wird erst, wenn in DIESER Dienst-Sitzung einmal
 * wirklich Musik zu hören war (`isPlaying == true`, kein Radiosender).
 * Ob gerade ein Weiterhör-Angebot offen ist, prüft zusätzlich Rust.
 *
 * Kein Timer, kein Abfragen: nur ein Merker, den die Player-Ereignisse setzen.
 */
class PlaySyncGate {

    /** Lief in dieser Sitzung schon einmal hörbar Musik? */
    var heardMusic = false
        private set

    /** Vom Dienst bei jedem `onIsPlayingChanged` aufgerufen. */
    fun onIsPlaying(isPlaying: Boolean, isStation: Boolean) {
        // Radio zählt nicht: Während Radio bleibt der Stand am Server ohnehin
        // der der Musik; ein reiner Radio-Abend soll ihn nicht anfassen.
        if (isPlaying && !isStation) heardMusic = true
    }

    /**
     * Darf jetzt gespeichert werden? [itemCount]: Einträge im Player,
     * [isStation]: läuft gerade ein Radiosender.
     */
    fun maySave(itemCount: Int, isStation: Boolean): Boolean =
        heardMusic && itemCount > 0 && !isStation
}
