package io.github.lama072004.nocturne

import android.content.Context
import android.util.Log
import com.google.common.util.concurrent.ListeningExecutorService
import com.google.common.util.concurrent.MoreExecutors
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/**
 * Kotlin-Seite der Kern-Funktionen von Rust, die NICHTS mit dem Klang zu tun
 * haben: Einrichten des Kerns, das Bauen von Server-Adressen und – damit die
 * App auch OHNE Flutter-Oberfläche eine vollständige Musik-App ist – der
 * Inhaltsbaum, das Starten/Fortsetzen von Warteschlangen und die Hörstatistik.
 *
 * WARUM baut Rust die Adressen und nicht Dart?
 * Stream- und Cover-Adressen enthalten Anmelde-Token und Salt. Würde Dart sie
 * fertig in die MediaItems legen, könnte jede App, die sich mit unserer
 * MediaSession verbindet, sie auslesen. Deshalb reisen nur noch IDs durch die
 * Session; der Dienst (bzw. der ArtworkProvider) holt sich die Adresse erst
 * im letzten Moment hier – innerhalb unseres eigenen Prozesses.
 *
 * VERTRAG mit `rust/src/jni_bridge.rs` (Namen nicht ändern!):
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeInit(dataDir: String, storageKey: byte[])
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeStreamUrl(songId: String) -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeCoverUrl(coverId: String, size: int) -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeBrowse(parentId: String, german: boolean) -> String
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeSearch(query: String) -> String
 *   Java_io_github_lama072004_nocturne_NativeCore_nativePlayFromMediaId(mediaId: String) -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeResume() -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeSavePosition(positionMs: long)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeSetNetwork(kind: int)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeReportPlay(entryId: String, listenedMs: long, durationMs: long, endedAtMs: long)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeNowPlaying(entryId: String)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeTransition(entryId: String, wrapped: boolean) -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeAutoplay(entryId: String) -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeSyncSave(entryId: String, positionMs: long)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeSetDeviceName(name: String)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeStationStream(stationId: String) -> String?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeRadioListen(stationId: String, stationName: String, secs: long, endedAtMs: long)
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeBackupExport(force: boolean) -> byte[]?
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeBackupCommit()
 *   Java_io_github_lama072004_nocturne_NativeCore_nativeBackupRestore(data: byte[]) -> String?
 *
 * Alle Aufrufe gehen über die kleinen Hüllen unten ([ensureInit],
 * [streamUrl], [coverUrl], [browse], …). Sie fangen `UnsatisfiedLinkError` ab:
 * Fehlt eine Funktion in der geladenen Bibliothek (alte Rust-Version), läuft
 * die App weiter, statt beim ersten Titel abzustürzen.
 *
 * THREADS: Alles außer [savePosition] und [setNetwork] kann blockieren (Netz)
 * und gehört auf [executor], NIE auf den Haupt-Thread.
 */
object NativeCore {
    private const val TAG = "NativeCore"

    /**
     * `false`, wenn die Rust-Bibliothek nicht geladen werden konnte.
     * Es ist dieselbe .so-Datei wie bei [NativeDsp]; Android lädt sie nur
     * einmal pro Prozess, ein zweites `loadLibrary` kostet nichts.
     */
    val available: Boolean = try {
        System.loadLibrary("rust_lib_musicplayer")
        true
    } catch (e: UnsatisfiedLinkError) {
        false
    }

    @Volatile
    private var initialized = false

    /**
     * Richtet den Rust-Kern ein, falls das in diesem Prozess noch nicht
     * passiert ist. Wird vom Dienst UND vom ArtworkProvider aufgerufen, weil
     * beide ohne laufende Flutter-UI starten können (Android Auto, fremde App
     * fragt ein Cover ab). Rust selbst ist ebenfalls idempotent; das Flag
     * hier spart nur den wiederholten Gang zum Schlüsselspeicher.
     *
     * @return `true`, wenn der Kern bereit ist.
     */
    @Synchronized
    fun ensureInit(context: Context): Boolean {
        if (initialized) return true
        if (!available) return false
        val app = context.applicationContext
        return try {
            nativeInit(app.filesDir.absolutePath, SecretStore.key(app))
            initialized = true
            true
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "nativeInit fehlt in der Rust-Bibliothek", e)
            false
        } catch (e: Exception) {
            // z. B. Schlüsselspeicher vorübergehend nicht erreichbar. Beim
            // nächsten Aufruf wird es erneut versucht.
            Log.w(TAG, "Rust-Kern konnte nicht eingerichtet werden", e)
            false
        }
    }

    /** Abspiel-Adresse eines Titels; `null` = nicht angemeldet / unbekannt. */
    fun streamUrl(songId: String): String? = guarded { nativeStreamUrl(songId) }

    /** Cover-Adresse in etwa [size] Pixeln; `null` = nicht angemeldet / unbekannt. */
    fun coverUrl(coverId: String, size: Int): String? = guarded { nativeCoverUrl(coverId, size) }

    private inline fun guarded(block: () -> String?): String? {
        if (!available) return null
        return try {
            block()?.takeIf { it.isNotBlank() }
        } catch (e: UnsatisfiedLinkError) {
            Log.w(TAG, "Rust-Funktion fehlt", e)
            null
        }
    }

    // -----------------------------------------------------------------------
    // Bibliothek, Wiedergabe-Start, Fortsetzen, Statistik
    // (für Android Auto, Assistent, Widgets und das Hören ohne Flutter-UI)
    // -----------------------------------------------------------------------

    /**
     * Eigener kleiner Thread-Pool für die Rust-Aufrufe, die ins NETZ gehen
     * können (Bibliothek durchsuchen, Warteschlange bauen, Scrobbeln).
     *
     * WARUM nicht [MediaCache.io]? Dieser eine Thread erledigt kurze
     * Datenbank-Zugriffe (Download-Index). Hinge er mehrere Sekunden an einem
     * langsamen Server, stünde auch das Auflösen der Titel und die
     * Download-Liste der Oberfläche still.
     *
     * AKKU: Bis zu 3 Threads, die sich nach 30 s Leerlauf selbst beenden
     * (allowCoreThreadTimeOut). Daemon-Threads halten den Prozess nicht am Leben.
     */
    val executor: ListeningExecutorService by lazy {
        val counter = AtomicInteger()
        val pool = ThreadPoolExecutor(
            3, 3, 30, TimeUnit.SECONDS, LinkedBlockingQueue(),
        ) { r -> Thread(r, "nocturne-net-${counter.incrementAndGet()}").apply { isDaemon = true } }
        pool.allowCoreThreadTimeOut(true)
        MoreExecutors.listeningDecorator(pool)
    }

    /**
     * Namen der `external`-Funktionen, die in der geladenen Bibliothek fehlen.
     *
     * WARUM? Die Rust-Seite dieser Funktionen kommt erst mit einem späteren
     * Build. Fehlt eine, wirft der ERSTE Aufruf `UnsatisfiedLinkError`. Wir
     * merken uns das und rufen sie danach gar nicht mehr auf – das spart das
     * Werfen und Loggen bei jedem Titelwechsel.
     */
    private val missing: MutableSet<String> = ConcurrentHashMap.newKeySet()

    /** Gemeinsame Hülle: Bibliothek da? Funktion bekannt? Fehler abfangen. */
    private inline fun <T> call(name: String, fallback: T, block: () -> T): T {
        if (!available || name in missing) return fallback
        return try {
            block()
        } catch (e: UnsatisfiedLinkError) {
            missing += name
            Log.w(TAG, "$name fehlt in der Rust-Bibliothek – wird ab jetzt übersprungen")
            fallback
        } catch (e: RuntimeException) {
            // Eine Rust-Panik o. ä., die als Java-Ausnahme ankommt: lieber
            // "nichts gefunden" als Absturz des Dienstes.
            Log.w(TAG, "$name fehlgeschlagen", e)
            fallback
        }
    }

    /** Kinder eines Ordners als JSON-Array (siehe [nativeBrowse]). Blockiert. */
    fun browse(parentId: String, german: Boolean): String =
        call("nativeBrowse", "[]") { nativeBrowse(parentId, german) ?: "[]" }

    /** Abspielbare Titel zu einem Suchbegriff als JSON-Array. Blockiert. */
    fun search(query: String): String =
        call("nativeSearch", "[]") { nativeSearch(query) ?: "[]" }

    /** Setzt in Rust die Warteschlange zu [mediaId]; `null` = unbekannt. Blockiert. */
    fun playFromMediaId(mediaId: String): String? =
        call("nativePlayFromMediaId", null) { nativePlayFromMediaId(mediaId)?.takeIf { it.isNotBlank() } }

    /** Gespeicherte Warteschlange samt Position; `null` = nichts gespeichert. Blockiert. */
    fun resume(): String? =
        call("nativeResume", null) { nativeResume()?.takeIf { it.isNotBlank() } }

    /**
     * Abspielbare Adresse eines Radiosenders als JSON `{"url":…,"hls":…}`
     * (.m3u/.pls sind dann schon aufgelöst); `null` = unbekannt oder nicht
     * erreichbar. Blockiert (Netz) -> nie auf dem Haupt-Thread.
     */
    fun stationStream(stationId: String): String? =
        call("nativeStationStream", null) { nativeStationStream(stationId)?.takeIf { it.isNotBlank() } }

    /**
     * Gehörtes Radio speichern (nur Zeit mit wirklich laufendem Ton). Ein
     * einzelner Datenbank-Eintrag – trotzdem NICHT auf dem Haupt-Thread: Eine
     * laufende Wiederherstellung hält die Datenbank-Sperre sekundenlang
     * (siehe `PlaybackService.dbWrites`).
     */
    fun radioListen(stationId: String, stationName: String, secs: Long, endedAtMs: Long) =
        call("nativeRadioListen", Unit) { nativeRadioListen(stationId, stationName, secs, endedAtMs) }

    /** Ein Datenbank-Eintrag; wie [radioListen] nicht auf dem Haupt-Thread. */
    fun savePosition(positionMs: Long) =
        call("nativeSavePosition", Unit) { nativeSavePosition(positionMs) }

    /** Schnell. [kind]: [NET_NONE], [NET_UNMETERED] oder [NET_METERED]. */
    fun setNetwork(kind: Int) = call("nativeSetNetwork", Unit) { nativeSetNetwork(kind) }

    /**
     * Titel wurde wirklich gehört. Blockiert evtl. (Netz) -> nur auf [executor].
     *
     * [durationMs]: Länge laut Player (0 = unbekannt). Rust nimmt sie, wenn
     * der Server keine Länge kennt – sonst zählte ein Titel ohne Server-
     * länge nur über die 4-Minuten-Grenze (Review R-001).
     * [endedAtMs]: `System.currentTimeMillis()` am Titelende. Der Verlauf
     * bekommt diesen Zeitpunkt, nicht den der (späteren) Verarbeitung auf
     * dem Netz-Thread – wichtig am Stichtag des Jahresrückblicks.
     */
    fun reportPlay(entryId: String, listenedMs: Long, durationMs: Long, endedAtMs: Long) =
        call("nativeReportPlay", Unit) { nativeReportPlay(entryId, listenedMs, durationMs, endedAtMs) }

    /** "Läuft gerade" an den Server. Blockiert evtl. (Netz) -> nur auf [executor]. */
    fun nowPlaying(entryId: String) = call("nativeNowPlaying", Unit) { nativeNowPlaying(entryId) }

    /**
     * Titelwechsel OHNE laufende Oberfläche: Rust führt seine Warteschlange
     * nach. Liefert die neue Liste als JSON, wenn der Player sie übernehmen
     * muss (z. B. neu gemischte Runde bei "Alle wiederholen"), sonst `null`.
     * Schreibt eine kleine Datei -> nicht auf dem Haupt-Thread aufrufen.
     */
    fun transition(entryId: String, wrapped: Boolean): String? =
        call("nativeTransition", null) {
            nativeTransition(entryId, wrapped)?.takeIf { it.isNotBlank() }
        }

    /**
     * Autoplay (Roadmap Punkt 2): [entryId] hat zu spielen begonnen. Ist es
     * der letzte Titel (und Autoplay an, „Wiederholen“ aus), liefert Rust
     * die anzuhängenden Einträge als JSON {"index":0,"positionMs":0,"items":[…]},
     * sonst `null`. Blockiert (Netz) -> nur auf [executor].
     */
    fun autoplay(entryId: String): String? =
        call("nativeAutoplay", null) { nativeAutoplay(entryId)?.takeIf { it.isNotBlank() } }

    /**
     * „Auf anderem Gerät weiterhören“ (Roadmap Punkt 3): Stand am Server
     * speichern. Rust prüft selbst Einstellung, Server-Art und Netz und
     * sendet Gleiches nicht doppelt. Blockiert (Netz) -> nur auf [executor].
     * [entryId] leer = unbekannt.
     */
    fun syncSave(entryId: String, positionMs: Long) =
        call("nativeSyncSave", Unit) { nativeSyncSave(entryId, positionMs) }

    /** Gerätename für den Client-Namen beim Speichern. Schnell. */
    fun setDeviceName(name: String) = call("nativeSetDeviceName", Unit) { nativeSetDeviceName(name) }

    /** Werte für [setNetwork] (Vertrag mit Rust). */
    const val NET_NONE = 0
    const val NET_UNMETERED = 1
    const val NET_METERED = 2

    /** Ersetzt das frühere `NativeDsp.nativeInit`. [storageKey]: 32 Byte, siehe SecretStore. */
    @JvmStatic external fun nativeInit(dataDir: String, storageKey: ByteArray)

    @JvmStatic external fun nativeStreamUrl(songId: String): String?

    @JvmStatic external fun nativeCoverUrl(coverId: String, size: Int): String?

    // HINWEIS zu den Rückgabetypen: Rust liefert laut Vertrag `String` (nie
    // null). Wir deklarieren trotzdem `String?`: Für JNI ist das dieselbe
    // Signatur, aber ein versehentliches null aus Rust führt dann nicht zu
    // einer NullPointerException mitten im Dienst.

    /** JSON-Array der Kinder von [parentId]; Wurzel = "root". Bei Fehler "[]". */
    @JvmStatic external fun nativeBrowse(parentId: String, german: Boolean): String?

    /** Wie [nativeBrowse], nur abspielbare Titel. */
    @JvmStatic external fun nativeSearch(query: String): String?

    /** JSON {"index","positionMs","items":[…]} oder null. */
    @JvmStatic external fun nativePlayFromMediaId(mediaId: String): String?

    /** Wie [nativePlayFromMediaId], mit gespeicherter Position; null = nichts gespeichert. */
    @JvmStatic external fun nativeResume(): String?

    /** JSON {"url","hls"} eines Radiosenders oder null. */
    @JvmStatic external fun nativeStationStream(stationId: String): String?

    @JvmStatic external fun nativeRadioListen(stationId: String, stationName: String, secs: Long, endedAtMs: Long)

    @JvmStatic external fun nativeSavePosition(positionMs: Long)

    @JvmStatic external fun nativeSetNetwork(kind: Int)

    @JvmStatic external fun nativeReportPlay(entryId: String, listenedMs: Long, durationMs: Long, endedAtMs: Long)

    @JvmStatic external fun nativeNowPlaying(entryId: String)

    /** JSON wie [nativePlayFromMediaId] oder null (= Liste im Player stimmt noch). */
    @JvmStatic external fun nativeTransition(entryId: String, wrapped: Boolean): String?

    /** JSON der ANZUHÄNGENDEN Einträge oder null (kein Autoplay). */
    @JvmStatic external fun nativeAutoplay(entryId: String): String?

    @JvmStatic external fun nativeSyncSave(entryId: String, positionMs: Long)

    @JvmStatic external fun nativeSetDeviceName(name: String)

    // -----------------------------------------------------------------------
    // Backup (Roadmap Punkt 7) – siehe BackupManager
    // -----------------------------------------------------------------------

    /**
     * Inhalt der Backup-Datei. Leeres Feld = seit dem letzten bestätigten
     * Backup unverändert (nur ohne [force]); `null` = Fehler. Liest die ganze
     * Datenbank -> nie auf dem Haupt-Thread.
     */
    fun backupExport(force: Boolean): ByteArray? =
        call("nativeBackupExport", null) { nativeBackupExport(force) }

    /** Die zuletzt erzeugte Datei liegt vollständig im Ordner. */
    fun backupCommit() = call("nativeBackupCommit", Unit) { nativeBackupCommit() }

    /**
     * Spielt ein Backup ein. `null` = geklappt, sonst Fehlercode
     * (`not_backup`, `too_new`, `corrupt:…`, `failed:…`). Fehlt die Funktion
     * in der Bibliothek, gilt das als Fehler – NIE als Erfolg.
     */
    fun backupRestore(data: ByteArray): String? =
        call("nativeBackupRestore", "failed:unavailable") { nativeBackupRestore(data) }

    @JvmStatic external fun nativeBackupExport(force: Boolean): ByteArray?

    @JvmStatic external fun nativeBackupCommit()

    @JvmStatic external fun nativeBackupRestore(data: ByteArray): String?
}
