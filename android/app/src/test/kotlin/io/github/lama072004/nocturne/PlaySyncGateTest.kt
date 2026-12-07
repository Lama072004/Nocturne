package io.github.lama072004.nocturne

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Regressionstest: Der Stand am Server darf nur überschrieben werden, wenn in
 * dieser Sitzung wirklich Musik zu hören war (siehe [PlaySyncGate]).
 */
class PlaySyncGateTest {

    @Test
    fun openingAndClosingWithoutPlayingNeverSaves() {
        val gate = PlaySyncGate()
        // Wiederhergestellte, pausierte Warteschlange; App wird weggewischt.
        assertFalse(gate.maySave(itemCount = 12, isStation = false))
        // Pause-Ereignis ohne vorheriges Abspielen ändert daran nichts.
        gate.onIsPlaying(isPlaying = false, isStation = false)
        assertFalse(gate.maySave(itemCount = 12, isStation = false))
    }

    @Test
    fun radioAloneDoesNotCount() {
        val gate = PlaySyncGate()
        gate.onIsPlaying(isPlaying = true, isStation = true)
        assertFalse(gate.maySave(itemCount = 3, isStation = false))
    }

    @Test
    fun afterRealPlaybackSavesStayAllowed() {
        val gate = PlaySyncGate()
        gate.onIsPlaying(isPlaying = true, isStation = false)
        gate.onIsPlaying(isPlaying = false, isStation = false)
        // Pause, Titelwechsel, Verlassen: speichern erlaubt …
        assertTrue(gate.maySave(itemCount = 3, isStation = false))
        // … aber nie mit leerer Liste oder während Radio läuft.
        assertFalse(gate.maySave(itemCount = 0, isStation = false))
        assertFalse(gate.maySave(itemCount = 3, isStation = true))
    }
}
