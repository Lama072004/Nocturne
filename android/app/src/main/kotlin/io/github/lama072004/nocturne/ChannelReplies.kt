package io.github.lama072004.nocturne

import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * Kleine Helfer für Plattform-Kanäle, ohne Android-Abhängigkeiten – deshalb
 * auf dem PC testbar (siehe ChannelRepliesTest).
 *
 * Entstanden aus Review R-001 (MainActivity.shareImage):
 *  1. Ein `Future` auf der Dart-Seite wartete ewig, wenn der Kanal inzwischen
 *     ersetzt war (Activity neu erzeugt): Die Antwort wurde dann gar nicht
 *     geschickt. [OnceResult] antwortet IMMER genau einmal.
 *  2. Zwei Teilvorgänge kurz hintereinander schrieben in DIESELBE Datei; der
 *     zweite überschrieb das Bild, während die Empfänger-App das erste noch
 *     las. [ShareFiles.uniqueName] vergibt je Vorgang einen eigenen Namen.
 */

/**
 * Hülle um ein [MethodChannel.Result], die höchstens EINMAL antwortet und
 * dabei nie wirft.
 *
 * WARUM nie werfen? Ist die Flutter-Engine schon abgebaut, landet die
 * Antwort nirgends – Flutter protokolliert das nur. Sollte eine künftige
 * Version dabei eine Ausnahme werfen, darf das den Hintergrund-Thread bzw.
 * den UI-Thread nicht abstürzen lassen. Eine verlorene Antwort an eine
 * Oberfläche, die es nicht mehr gibt, ist harmlos; ein Absturz nicht.
 *
 * WARUM höchstens einmal? Flutter verbietet eine zweite Antwort
 * („Reply already submitted“ -> IllegalStateException). Mit dieser Hülle
 * darf jeder Fehlerpfad bedenkenlos antworten.
 */
class OnceResult(private val delegate: MethodChannel.Result) : MethodChannel.Result {
    private val answered = AtomicBoolean(false)

    /** `true`, sobald eine Antwort (Erfolg, Fehler, nicht vorhanden) raus ist. */
    val isAnswered: Boolean get() = answered.get()

    private inline fun once(block: () -> Unit) {
        if (!answered.compareAndSet(false, true)) return
        try {
            block()
        } catch (e: Exception) {
            // Siehe Klassen-Kommentar: Antwort an eine abgebaute Engine.
        }
    }

    override fun success(result: Any?) = once { delegate.success(result) }

    override fun error(errorCode: String, errorMessage: String?, errorDetails: Any?) =
        once { delegate.error(errorCode, errorMessage, errorDetails) }

    override fun notImplemented() = once { delegate.notImplemented() }
}

/** Dateien für das Teilen-Menü im Cache-Ordner `share/`. */
object ShareFiles {
    /** Fortlaufende Nummer: zwei Vorgänge in derselben Millisekunde bleiben getrennt. */
    private val sequence = AtomicInteger()

    /** So lange darf eine geteilte Datei liegen bleiben (Empfänger liest evtl. spät). */
    const val KEEP_MS = 24L * 60 * 60 * 1000

    /**
     * Eindeutiger Dateiname je Teilvorgang, z. B. `year_in_sound_1765..._3.png`.
     * Nur Buchstaben, Ziffern und `_` – passt zu jedem Dateisystem.
     */
    fun uniqueName(prefix: String, nowMs: Long, seq: Int = sequence.incrementAndGet()): String =
        "${prefix}_${nowMs}_$seq.png"

    /**
     * Entfernt alte Teilen-Dateien, damit sich der Cache nicht füllt (jeder
     * Vorgang hat ja jetzt eine eigene Datei). Jüngere als [KEEP_MS] bleiben:
     * Die Empfänger-App (Messenger) liest das Bild oft erst, wenn der Nutzer
     * dort auf „Senden“ tippt.
     *
     * @return Zahl der gelöschten Dateien.
     */
    fun cleanup(dir: File, nowMs: Long, keepMs: Long = KEEP_MS): Int {
        val files = dir.listFiles() ?: return 0
        var removed = 0
        for (f in files) {
            if (f.isFile && nowMs - f.lastModified() > keepMs && f.delete()) removed++
        }
        return removed
    }
}

/**
 * Lesbarer Gerätename für „Auf anderem Gerät weiterhören“ (Roadmap Punkt 3):
 * Er steht im Client-Namen, den der Server als `changedBy` speichert, und
 * erscheint am anderen Gerät in der Frage („Vom Pixel 7 weiterhören?“).
 *
 * Reine Funktion (Hersteller und Modell als Parameter statt `Build.*`), damit
 * sie auf dem PC testbar ist. Viele Modelle enthalten den Hersteller schon
 * („Pixel 7“ bei Google nicht, „SM-S911B“ bei Samsung nicht, aber „Nokia 8.3“
 * bei HMD); doppelt („Nokia Nokia 8.3“) soll er nicht erscheinen.
 */
object DeviceLabel {
    fun of(maker: String?, model: String?): String {
        val m = maker.orEmpty().trim()
        val mo = model.orEmpty().trim()
        return when {
            mo.isEmpty() -> m.ifEmpty { "Android" }
            m.isEmpty() || mo.startsWith(m, ignoreCase = true) -> mo
            else -> "${m.replaceFirstChar { it.uppercase() }} $mo"
        }
    }

    /** Für dieses Gerät. */
    fun current(): String = of(android.os.Build.MANUFACTURER, android.os.Build.MODEL)
}
