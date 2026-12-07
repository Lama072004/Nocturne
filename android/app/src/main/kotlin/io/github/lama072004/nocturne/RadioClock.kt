package io.github.lama072004.nocturne

/**
 * Stoppuhr für die Hörzeit je Radiosender (Roadmap Punkt 2b).
 *
 * Reine Rechnung ohne Android, damit sie auf dem PC getestet werden kann
 * (RadioClockTest).
 *
 * WARUM so? Gezählt wird nur, solange WIRKLICH Ton läuft. Der Dienst meldet
 * dazu jede Änderung über [update]: "jetzt läuft Sender X" oder "jetzt läuft
 * nichts" (Pause, Puffern, Fehler, Titel). Es gibt KEINEN Timer (Akku) – nur
 * die Differenz zweier Zeitpunkte. [nowMs] muss eine Uhr sein, die auch im
 * Tiefschlaf weiterläuft (`SystemClock.elapsedRealtime`).
 *
 * Gespeichert wird in ganzen Sekunden. Der Rest unter einer Sekunde wandert in
 * den nächsten Abschnitt DESSELBEN Senders, damit häufiges kurzes Puffern
 * keine Zeit verschluckt.
 */
class RadioClock {

    /** Ein fertiger Abschnitt zum Speichern. */
    data class Segment(val stationId: String, val stationName: String, val secs: Long)

    private var runningId: String? = null
    private var runningName = ""
    private var since = 0L

    private var carryId: String? = null
    private var carryMs = 0L

    /**
     * Neuer Zustand: [stationId] läuft hörbar, `null` = kein Radio-Ton.
     * Läuft derselbe Sender weiter, passiert nichts.
     *
     * @return der gerade beendete Abschnitt, falls mindestens 1 s lang.
     */
    fun update(stationId: String?, stationName: String, nowMs: Long): Segment? {
        if (stationId == runningId) return null
        val done = finish(nowMs)
        if (stationId != null) {
            runningId = stationId
            runningName = stationName
            since = nowMs
        }
        return done
    }

    /**
     * Zwischenstand sichern, ohne die Zählung zu beenden – nur wenn der
     * laufende Abschnitt mindestens [minMs] lang ist. Der Dienst ruft das bei
     * Titelwechseln des Senders auf: So geht bei stundenlangem Hören und
     * hartem Prozessende nicht alles verloren, und es braucht trotzdem keinen
     * Timer.
     */
    fun checkpoint(nowMs: Long, minMs: Long): Segment? {
        val id = runningId ?: return null
        if (nowMs - since < minMs) return null
        val name = runningName
        val done = finish(nowMs)
        runningId = id
        runningName = name
        since = nowMs
        return done
    }

    private fun finish(nowMs: Long): Segment? {
        val id = runningId ?: return null
        runningId = null
        val total = (nowMs - since).coerceAtLeast(0L) + if (carryId == id) carryMs else 0L
        carryId = id
        carryMs = total % 1000
        val secs = total / 1000
        return if (secs > 0) Segment(id, runningName, secs) else null
    }
}
