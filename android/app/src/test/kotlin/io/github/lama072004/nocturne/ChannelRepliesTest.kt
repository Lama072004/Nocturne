package io.github.lama072004.nocturne

import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Regressionstests zu Review R-001 (MainActivity.shareImage):
 *  - jede Kanal-Anfrage bekommt genau EINE Antwort, auch auf Fehlerpfaden,
 *  - jeder Teilvorgang schreibt in eine eigene Datei,
 *  - alte Teilen-Dateien werden aufgeräumt, frische bleiben.
 */
class ChannelRepliesTest {

    /** Zählt Antworten; wirft auf Wunsch wie eine abgebaute Engine. */
    private class Recorder(private val throwOnReply: Boolean = false) : MethodChannel.Result {
        val replies = mutableListOf<String>()
        override fun success(result: Any?) {
            replies += "success:$result"
            if (throwOnReply) throw IllegalStateException("Engine weg")
        }
        override fun error(errorCode: String, errorMessage: String?, errorDetails: Any?) {
            replies += "error:$errorCode"
            if (throwOnReply) throw IllegalStateException("Engine weg")
        }
        override fun notImplemented() {
            replies += "notImplemented"
        }
    }

    @Test
    fun answersExactlyOnce() {
        val rec = Recorder()
        val once = OnceResult(rec)
        assertFalse(once.isAnswered)
        once.error("stale_channel", null, null)
        // Ein zweiter Pfad (z. B. Fehler nach Erfolg) darf nicht noch einmal antworten.
        once.success(true)
        once.notImplemented()
        assertEquals(listOf("error:stale_channel"), rec.replies)
        assertTrue(once.isAnswered)
    }

    @Test
    fun replyToADeadEngineDoesNotThrow() {
        val rec = Recorder(throwOnReply = true)
        val once = OnceResult(rec)
        once.success(1) // darf nicht werfen
        assertEquals(1, rec.replies.size)
    }

    @Test
    fun everyShareGetsItsOwnFile() {
        val a = ShareFiles.uniqueName("year_in_sound", 1_000L)
        val b = ShareFiles.uniqueName("year_in_sound", 1_000L) // dieselbe Millisekunde
        assertNotEquals(a, b)
        assertTrue(a.startsWith("year_in_sound_1000_") && a.endsWith(".png"))
        assertEquals("x_5_7.png", ShareFiles.uniqueName("x", 5L, 7))
    }

    @Test
    fun cleanupRemovesOnlyOldFiles() {
        val dir = Files.createTempDirectory("share").toFile()
        try {
            val now = 10L * ShareFiles.KEEP_MS
            val old = File(dir, "alt.png").apply { writeText("a"); setLastModified(now - ShareFiles.KEEP_MS - 1_000) }
            val fresh = File(dir, "neu.png").apply { writeText("b"); setLastModified(now - 1_000) }
            assertEquals(1, ShareFiles.cleanup(dir, now))
            assertFalse(old.exists())
            assertTrue(fresh.exists())
            // Fehlender Ordner: kein Absturz.
            assertEquals(0, ShareFiles.cleanup(File(dir, "gibtsnicht"), now))
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun deviceLabelAvoidsDoubleMakerAndEmptyNames() {
        assertEquals("Google Pixel 8", DeviceLabel.of("Google", "Pixel 8"))
        assertEquals("Nokia 8.3", DeviceLabel.of("nokia", "Nokia 8.3"))
        assertEquals("Samsung SM-S911B", DeviceLabel.of("samsung", "SM-S911B"))
        assertEquals("Fairphone", DeviceLabel.of(" Fairphone ", ""))
        assertEquals("Android", DeviceLabel.of(null, null))
    }
}
