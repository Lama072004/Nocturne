package io.github.lama072004.nocturne

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * Prüft die Hörzeit-Rechnung für Radiosender: Pausen zählen nicht, Reste unter
 * einer Sekunde gehen nicht verloren, Senderwechsel trennt sauber.
 */
class RadioClockTest {

    private fun seg(id: String, name: String, secs: Long) = RadioClock.Segment(id, name, secs)

    @Test
    fun onlyAudibleTimeCounts() {
        val clock = RadioClock()
        assertNull(clock.update("a", "Alpha", 1_000))
        // Derselbe Zustand noch einmal: Der Anfang bleibt.
        assertNull(clock.update("a", "Alpha", 5_000))
        assertEquals(seg("a", "Alpha", 60), clock.update(null, "", 61_000))
        // Pause von 10 Minuten zählt nicht.
        assertNull(clock.update("a", "Alpha", 661_000))
        assertEquals(seg("a", "Alpha", 30), clock.update(null, "", 691_000))
        assertNull(clock.update(null, "", 900_000))
    }

    @Test
    fun shortRemaindersAreCarriedPerStation() {
        val clock = RadioClock()
        clock.update("a", "A", 0)
        assertNull(clock.update(null, "", 600))
        clock.update("a", "A", 10_000)
        assertEquals(seg("a", "A", 1), clock.update(null, "", 10_600))
        // Rest von "a" darf nicht bei "b" landen.
        clock.update("b", "B", 20_000)
        assertNull(clock.update(null, "", 20_900))
    }

    @Test
    fun switchingStationsClosesTheOldOne() {
        val clock = RadioClock()
        clock.update("a", "A", 0)
        assertEquals(seg("a", "A", 5), clock.update("b", "B", 5_000))
        assertEquals(seg("b", "B", 7), clock.update(null, "", 12_000))
    }

    @Test
    fun checkpointKeepsRunningWithoutCountingTwice() {
        val clock = RadioClock()
        assertNull(clock.checkpoint(1_000, 0))
        clock.update("a", "A", 0)
        assertNull(clock.checkpoint(100_000, 300_000))
        assertEquals(seg("a", "A", 400), clock.checkpoint(400_000, 300_000))
        assertEquals(seg("a", "A", 100), clock.update(null, "", 500_000))
    }
}
