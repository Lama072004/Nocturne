package io.github.lama072004.nocturne

import android.app.Activity
import android.content.Intent
import android.os.Handler
import android.os.Looper
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel

/**
 * Verbindung Dart <-> Backup (Roadmap Punkt 7).
 *
 * MethodChannel "musicplayer/backup":
 *  - status -> Map (folder, hasFolder, auto, lastOkMs, lastError, lastErrorMs)
 *  - pickFolder -> Map (neuer Status) oder null (abgebrochen). Öffnet die
 *      System-Ordnerauswahl; die Erlaubnis wird dauerhaft gemacht.
 *  - setAuto(enabled: Boolean) -> Map (neuer Status); plant/entfernt den Tagesauftrag
 *  - backupNow -> Map (neuer Status; ein Fehler steht in lastError)
 *  - listBackups -> List<Map(name, modifiedMs, size)>, neueste zuerst
 *  - restore(name: String) -> String? (null = geklappt, sonst Fehlercode)
 *  - forgetFolder -> Map (neuer Status)
 *
 * Alles, was Dateien oder die Datenbank berührt, läuft auf
 * [NativeCore.executor], nie auf dem Haupt-Thread. Jede Anfrage bekommt genau
 * eine Antwort ([OnceResult]).
 */
class BackupBridge(private val activity: Activity, messenger: BinaryMessenger) {
    private val channel = MethodChannel(messenger, "musicplayer/backup")
    private val main = Handler(Looper.getMainLooper())
    private val manager = BackupManager(activity)

    /** Offene Ordnerauswahl; höchstens eine zur Zeit. */
    private var pendingPick: MethodChannel.Result? = null

    fun attach() {
        channel.setMethodCallHandler { call, raw ->
            val result = OnceResult(raw)
            when (call.method) {
                "status" -> background(result) { manager.status() }
                "pickFolder" -> pickFolder(result)
                "setAuto" -> {
                    val enabled = call.argument<Boolean>("enabled") ?: false
                    background(result) {
                        manager.setAuto(enabled)
                        BackupJobService.sync(activity.applicationContext)
                        manager.status()
                    }
                }
                "backupNow" -> background(result) {
                    manager.backup(auto = false)
                    manager.status()
                }
                "listBackups" -> background(result) {
                    manager.listBackups().map {
                        mapOf("name" to it.name, "modifiedMs" to it.modifiedMs, "size" to it.size)
                    }
                }
                "restore" -> {
                    val name = call.argument<String>("name")
                    if (name.isNullOrEmpty()) {
                        result.error("bad_args", "Name fehlt", null)
                    } else {
                        background(result) { manager.restore(name) }
                    }
                }
                "forgetFolder" -> background(result) {
                    manager.forgetFolder()
                    BackupJobService.sync(activity.applicationContext)
                    manager.status()
                }
                else -> result.notImplemented()
            }
        }
    }

    fun detach() {
        channel.setMethodCallHandler(null)
        pendingPick?.error("detached", "Oberfläche wurde neu aufgebaut", null)
        pendingPick = null
    }

    private fun background(result: MethodChannel.Result, block: () -> Any?) {
        NativeCore.executor.execute {
            try {
                val value = block()
                main.post { result.success(value) }
            } catch (e: Exception) {
                main.post { result.error("backup_failed", e.message, null) }
            }
        }
    }

    private fun pickFolder(result: MethodChannel.Result) {
        pendingPick?.success(null) // eine ältere Auswahl gilt als abgebrochen
        pendingPick = result
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION,
            )
        }
        try {
            activity.startActivityForResult(intent, REQUEST_PICK_FOLDER)
        } catch (e: Exception) {
            // Kein Dateimanager vorhanden (sehr selten, z. B. abgespeckte Geräte).
            pendingPick = null
            result.error("no_picker", e.message, null)
        }
    }

    /** Von [MainActivity.onActivityResult] weitergereicht. @return true, wenn es unsere Anfrage war. */
    fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
        if (requestCode != REQUEST_PICK_FOLDER) return false
        val result = pendingPick ?: return true
        pendingPick = null
        val tree = data?.data
        if (resultCode != Activity.RESULT_OK || tree == null) {
            result.success(null)
            return true
        }
        background(result) {
            manager.setFolder(tree)
            BackupJobService.sync(activity.applicationContext)
            manager.status()
        }
        return true
    }

    companion object {
        private const val REQUEST_PICK_FOLDER = 0x4E42
    }
}
