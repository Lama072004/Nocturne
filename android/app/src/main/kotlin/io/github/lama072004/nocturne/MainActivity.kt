package io.github.lama072004.nocturne

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/**
 * Einstiegspunkt der App. Die Activity enthält nur die Flutter-UI.
 *
 * Die Wiedergabe läuft bewusst NICHT hier, sondern im PlaybackService:
 * Die Activity wird von Android beendet, sobald die App im Hintergrund ist –
 * die Musik soll aber weiterlaufen.
 *
 * Kanäle (neben PlayerBridge, DownloadBridge und BackupBridge):
 *  - MethodChannel "musicplayer/system":
 *      storageKey -> ByteArray (32 Byte, siehe SecretStore). Dart reicht ihn
 *      an Rust weiter, damit Rust die Anmeldedaten verschlüsselt ablegen
 *      kann. Es ist derselbe Schlüssel, den der Dienst über
 *      NativeCore.nativeInit übergibt.
 *      shareImage(bytes: ByteArray (PNG), text: String?, title: String?)
 *        -> öffnet das Android-Teilen-Menü mit dem Bild (Jahresrückblick).
 *      deviceName -> String (Hersteller + Modell, für die Warteschlangen-
 *        Synchronisierung: „Stand von Pixel 8“).
 *    Jede Anfrage bekommt genau eine Antwort (siehe [OnceResult]).
 */
class MainActivity : FlutterActivity() {

    private var playerBridge: PlayerBridge? = null
    private var downloadBridge: DownloadBridge? = null
    private var backupBridge: BackupBridge? = null
    private var systemChannel: MethodChannel? = null
    private val main = Handler(Looper.getMainLooper())

    override fun onCreate(savedInstanceState: Bundle?) {
        // Schlüssel schon JETZT holen, während `super.onCreate` die Flutter-
        // Engine hochfährt: Der KeyStore-Zugriff dauert im Emulator 60 bis
        // 200 ms und soll nicht erst danach beginnen. SecretStore merkt sich das
        // Ergebnis und ist synchronisiert; die spätere Anfrage aus Dart bekommt
        // es dann sofort. Fehler zeigt erst diese Anfrage.
        val app = applicationContext
        Thread({ runCatching { SecretStore.key(app) } }, "nocturne-key").start()
        super.onCreate(savedInstanceState)
        askForNotificationPermission()
    }

    /**
     * Ab Android 13 braucht jede Benachrichtigung die Zustimmung des Nutzers.
     * Ohne sie wäre der Fortschritt der Downloads unsichtbar. (Die
     * Mediensteuerung selbst zeigt Android auch ohne diese Erlaubnis.)
     * Android merkt sich die Antwort; gefragt wird nur, solange noch keine
     * Entscheidung getroffen wurde.
     */
    private fun askForNotificationPermission() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        val permission = Manifest.permission.POST_NOTIFICATIONS
        if (checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(permission), 1)
        }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        val messenger = flutterEngine.dartExecutor.binaryMessenger
        playerBridge = PlayerBridge(applicationContext, messenger).also { it.attach() }
        downloadBridge = DownloadBridge(applicationContext, messenger).also { it.attach() }
        // Backup braucht die Activity selbst (System-Ordnerauswahl).
        backupBridge = BackupBridge(this, messenger).also { it.attach() }
        // Tagesauftrag sicherstellen (z. B. nach einem App-Update, das
        // geplante Aufträge verwirft). Ein schon geplanter bleibt unverändert.
        MediaCache.io.execute { BackupJobService.sync(applicationContext) }
        systemChannel = MethodChannel(messenger, "musicplayer/system").also { channel ->
            channel.setMethodCallHandler { call, rawResult ->
                // JEDER Aufruf bekommt genau eine Antwort – auch wenn der
                // Kanal inzwischen ersetzt wurde. Sonst wartet das Future in
                // Dart ewig (Review R-001). OnceResult schluckt Antworten an
                // eine abgebaute Engine und verhindert eine zweite Antwort.
                val result = OnceResult(rawResult)
                when (call.method) {
                    // Der KeyStore-Zugriff dauert einige Millisekunden und
                    // kann beim ersten Mal einen Schlüssel erzeugen -> nicht
                    // auf dem UI-Thread. Eigener Thread statt `MediaCache.io`:
                    // Dort stünde der App-Start hinter anderen Arbeiten an.
                    "storageKey" -> Thread({
                        try {
                            val key = SecretStore.key(applicationContext)
                            main.post { result.success(key) }
                        } catch (e: Exception) {
                            main.post { result.error("keystore_failed", e.message, null) }
                        }
                    }, "nocturne-key-reply").start()
                    // Gerätename für „Auf anderem Gerät weiterhören?“: Rust
                    // gibt ihn beim Speichern der Warteschlange am Server mit
                    // (Subsonic `changedBy`), damit andere Geräte sehen, von
                    // wem der Stand stammt. Nur Hersteller + Modell, nichts
                    // Persönliches.
                    "deviceName" -> result.success(DeviceLabel.current())
                    "shareImage" -> {
                        val bytes = call.argument<ByteArray>("bytes")
                        if (bytes == null || bytes.isEmpty()) {
                            result.error("no_image", "Kein Bild übergeben", null)
                        } else {
                            shareImage(
                                bytes,
                                call.argument<String>("text"),
                                call.argument<String>("title"),
                                channel,
                                result,
                            )
                        }
                    }
                    else -> result.notImplemented()
                }
            }
        }
    }

    /**
     * Teilt ein PNG über das Android-Teilen-Menü.
     *
     * WARUM selbst gebaut statt eines Flutter-Pakets (share_plus)? Wir
     * brauchen genau einen Fall (ein Bild + Text). Dafür reichen
     * `FileProvider` aus androidx.core (ist schon eingebunden) und ein
     * Intent; ein Paket brächte mehrere weitere Abhängigkeiten mit.
     *
     * Die Datei liegt im Cache (`cacheDir/share/`) unter einem EIGENEN Namen
     * je Teilvorgang (Review R-001: vorher überschrieb ein zweites Teilen
     * das Bild, das die Empfänger-App gerade noch las). Dateien älter als
     * einen Tag räumt der nächste Vorgang weg; Android darf den Cache bei
     * Platzmangel ohnehin leeren. Die Empfänger-App bekommt nur für diese
     * eine Adresse eine Lese-Erlaubnis (FLAG_GRANT_READ_URI_PERMISSION), der
     * Provider selbst ist nicht exportiert.
     *
     * Antwort an Dart: IMMER genau eine (über [OnceResult]) – Erfolg, Fehler
     * oder „Kanal veraltet“ –, damit das Future nie hängen bleibt.
     */
    private fun shareImage(
        bytes: ByteArray,
        text: String?,
        title: String?,
        channel: MethodChannel,
        result: MethodChannel.Result,
    ) {
        // Schreiben auf einem Hintergrund-Thread (Datei-Zugriff), das
        // Starten des Menüs danach auf dem UI-Thread.
        MediaCache.io.execute {
            try {
                val dir = java.io.File(cacheDir, "share").apply { mkdirs() }
                val now = System.currentTimeMillis()
                ShareFiles.cleanup(dir, now)
                val file = java.io.File(dir, ShareFiles.uniqueName("year_in_sound", now))
                file.writeBytes(bytes)
                val uri = androidx.core.content.FileProvider.getUriForFile(
                    this, "$packageName.share", file,
                )
                main.post {
                    // Activity/Engine inzwischen ersetzt: Das Menü gehört zu
                    // einer Oberfläche, die es nicht mehr gibt. Trotzdem
                    // antworten, damit Dart nicht ewig wartet.
                    if (systemChannel !== channel) {
                        result.error("stale_channel", "Oberfläche wurde neu aufgebaut", null)
                        return@post
                    }
                    try {
                        val send = android.content.Intent(android.content.Intent.ACTION_SEND).apply {
                            type = "image/png"
                            putExtra(android.content.Intent.EXTRA_STREAM, uri)
                            if (!text.isNullOrBlank()) putExtra(android.content.Intent.EXTRA_TEXT, text)
                            // ClipData: Nur so zeigt das Teilen-Menü ab
                            // Android 10 eine Vorschau des Bildes.
                            clipData = android.content.ClipData.newRawUri(null, uri)
                            addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
                        }
                        startActivity(android.content.Intent.createChooser(send, title))
                        result.success(true)
                    } catch (e: Exception) {
                        result.error("share_failed", e.message, null)
                    }
                }
            } catch (e: Exception) {
                main.post { result.error("share_failed", e.message, null) }
            }
        }
    }

    /**
     * Ergebnis der System-Ordnerauswahl (Backup). startActivityForResult ist
     * zwar als veraltet markiert, FlutterActivity ist aber keine
     * ComponentActivity – die Activity-Result-API steht hier nicht zur Verfügung.
     */
    @Deprecated("Siehe Kommentar: FlutterActivity bietet keine Activity-Result-API")
    @Suppress("DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: android.content.Intent?) {
        if (backupBridge?.onActivityResult(requestCode, resultCode, data) == true) return
        super.onActivityResult(requestCode, resultCode, data)
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        playerBridge?.detach()
        playerBridge = null
        downloadBridge?.detach()
        downloadBridge = null
        backupBridge?.detach()
        backupBridge = null
        systemChannel?.setMethodCallHandler(null)
        systemChannel = null
        super.cleanUpFlutterEngine(flutterEngine)
    }
}
