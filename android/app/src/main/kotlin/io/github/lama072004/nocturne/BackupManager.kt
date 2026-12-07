package io.github.lama072004.nocturne

import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.database.Cursor
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.Settings
import android.util.Log
import java.io.ByteArrayOutputStream
import java.io.IOException

/**
 * Backup im vom Nutzer gewählten Ordner (Roadmap Punkt 7) – die Android-Hälfte.
 *
 * WAS gesichert wird, entscheidet der Rust-Kern (`rust/src/core/backup.rs`,
 * über [NativeCore.backupExport]); hier geht es nur um den ORDNER:
 *  - Der Nutzer wählt ihn über das Storage Access Framework
 *    (`ACTION_OPEN_DOCUMENT_TREE`). Die Erlaubnis wird dauerhaft gemacht
 *    (`takePersistableUriPermission`), damit auch der nächtliche Auftrag ohne
 *    App darauf schreiben darf. So braucht die App KEINE Speicher-Berechtigung,
 *    und das Backup überlebt eine Neuinstallation (z. B. in „Dokumente“ oder
 *    einem Cloud-Ordner).
 *  - Jeder Lauf schreibt eine NEUE Datei, erst unter `.part`, dann umbenannt
 *    ([BackupFiles]). Ältere Stände werden erst gelöscht, wenn der neue
 *    vollständig liegt; es bleiben die letzten fünf DIESES Geräts. Dateien
 *    anderer Geräte im selben (z. B. Cloud-)Ordner bleiben unangetastet
 *    ([device], Kennung im Dateinamen).
 *
 * Nur Framework-Klassen (DocumentsContract), keine zusätzliche Bibliothek.
 *
 * THREADS: Alles hier blockiert (Datei, Datenbank) -> nie auf dem
 * Haupt-Thread. Ein gemeinsames Schloss ([LOCK]) sorgt dafür, dass der
 * nächtliche Auftrag und „Jetzt sichern“ nie gleichzeitig schreiben.
 */
class BackupManager(context: Context) {
    private val app = context.applicationContext
    private val prefs: SharedPreferences = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** Gewählter Ordner (Baum-URI) oder `null`. */
    val folder: Uri?
        get() = prefs.getString(KEY_TREE, null)?.let(Uri::parse)

    val autoEnabled: Boolean
        get() = prefs.getBoolean(KEY_AUTO, false)

    /**
     * Kennung dieses Geräts im Dateinamen ([BackupFiles.deviceTag]).
     *
     * Grundlage ist ANDROID_ID: Sie ist je Gerät (und App-Signatur) fest und
     * übersteht eine Neuinstallation – so räumt die neu installierte App ihre
     * eigenen alten Backups weiter auf. Fehlt sie (sehr selten), dient eine
     * einmal erzeugte Zufallszahl; die liegt in EIGENEN Prefs, weil
     * [forgetFolder] die Backup-Prefs komplett leert.
     */
    private val device: String by lazy {
        val androidId = try {
            Settings.Secure.getString(app.contentResolver, Settings.Secure.ANDROID_ID)
        } catch (e: Exception) {
            null
        }
        val seed = androidId?.takeIf { it.isNotBlank() } ?: run {
            val p = app.getSharedPreferences(DEVICE_PREFS, Context.MODE_PRIVATE)
            p.getString(KEY_DEVICE_SEED, null) ?: java.util.UUID.randomUUID().toString().also {
                p.edit().putString(KEY_DEVICE_SEED, it).apply()
            }
        }
        BackupFiles.deviceTag(seed)
    }

    /** Stand für die Einstellungen: Ordnername, automatisch an/aus, letztes Backup, letzter Fehler. */
    fun status(): Map<String, Any?> = mapOf(
        "folder" to folder?.let { folderName(it) },
        "hasFolder" to (folder != null),
        "auto" to autoEnabled,
        "lastOkMs" to prefs.getLong(KEY_LAST_OK, 0L),
        "lastError" to prefs.getString(KEY_LAST_ERROR, null),
        "lastErrorMs" to prefs.getLong(KEY_LAST_ERROR_MS, 0L),
    )

    /**
     * Übernimmt den gewählten Ordner. Die Lese-/Schreib-Erlaubnis wird
     * dauerhaft gemacht; die eines vorher gewählten anderen Ordners geben wir
     * zurück (Android begrenzt die Zahl dauerhafter Erlaubnisse je App).
     */
    fun setFolder(tree: Uri) {
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        app.contentResolver.takePersistableUriPermission(tree, flags)
        val old = folder
        if (old != null && old != tree) releaseQuietly(old)
        prefs.edit()
            .putString(KEY_TREE, tree.toString())
            .remove(KEY_LAST_ERROR)
            .remove(KEY_LAST_ERROR_MS)
            .apply()
    }

    fun setAuto(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_AUTO, enabled).apply()
    }

    /** Ordner vergessen (Erlaubnis zurückgeben, Auftrag beenden). */
    fun forgetFolder() {
        folder?.let(::releaseQuietly)
        prefs.edit().clear().apply()
    }

    private fun releaseQuietly(tree: Uri) {
        try {
            val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
            app.contentResolver.releasePersistableUriPermission(tree, flags)
        } catch (e: SecurityException) {
            // Erlaubnis gab es schon nicht mehr – nichts zu tun.
        }
    }

    /** Hat die App (noch) Schreibrecht auf den Ordner? Der Nutzer kann es jederzeit entziehen. */
    private fun canWrite(tree: Uri): Boolean =
        app.contentResolver.persistedUriPermissions.any { it.uri == tree && it.isWritePermission && it.isReadPermission }

    // -----------------------------------------------------------------------
    // Sichern
    // -----------------------------------------------------------------------

    /**
     * Ein Backup-Lauf. [auto] = vom nächtlichen Auftrag: dann höchstens einmal
     * am Tag ([BackupFiles.autoDue]) und nur, wenn sich seit dem letzten
     * Backup etwas geändert hat (prüft Rust). „Jetzt sichern“ schreibt immer.
     *
     * @return `null` = geklappt (oder nichts zu tun), sonst ein Fehlercode.
     */
    fun backup(auto: Boolean): String? = synchronized(LOCK) {
        val tree = folder ?: return@synchronized "no_folder"
        if (auto && !autoEnabled) return@synchronized null
        val now = System.currentTimeMillis()
        if (auto && !BackupFiles.autoDue(prefs.getLong(KEY_LAST_OK, 0L), now)) return@synchronized null
        if (!canWrite(tree)) return@synchronized fail("folder_missing")
        if (!NativeCore.ensureInit(app)) return@synchronized fail("core_unavailable")

        val bytes = NativeCore.backupExport(force = !auto) ?: return@synchronized fail("export_failed")
        if (bytes.isEmpty()) {
            // Unverändert seit dem letzten Backup: nichts schreiben (spart
            // Akku und Platz) – das letzte Backup ist ja noch aktuell.
            return@synchronized null
        }
        val name = BackupFiles.fileName(now, device)
        try {
            writeNewFile(tree, name, bytes)
        } catch (e: Exception) {
            Log.w(TAG, "Backup konnte nicht geschrieben werden", e)
            return@synchronized fail(
                if (e is SecurityException || e is IllegalArgumentException) "folder_missing"
                else BackupFiles.writeErrorCode(e.message),
            )
        }
        // Erst jetzt gilt der Inhalt als gesichert (Fingerabdruck in Rust).
        NativeCore.backupCommit()
        prefs.edit()
            .putLong(KEY_LAST_OK, now)
            .remove(KEY_LAST_ERROR)
            .remove(KEY_LAST_ERROR_MS)
            .apply()
        prune(tree, keepName = name)
        null
    }

    private fun fail(code: String): String {
        prefs.edit()
            .putString(KEY_LAST_ERROR, code)
            .putLong(KEY_LAST_ERROR_MS, System.currentTimeMillis())
            .apply()
        return code
    }

    /**
     * Schreibt die Datei vollständig unter `<name>.part` und benennt sie erst
     * danach um. Kann der Anbieter nicht umbenennen (manche Cloud-Ordner),
     * wird direkt unter dem echten Namen geschrieben und die Teil-Datei
     * entfernt; bricht DAS ab, wird die halbe Datei gelöscht. In keinem Fall
     * liegt danach eine halbe Datei unter einem Backup-Namen.
     */
    private fun writeNewFile(tree: Uri, name: String, bytes: ByteArray) {
        val resolver = app.contentResolver
        val parent = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        // „application/octet-stream“: Bei „application/json“ hängen manche
        // Anbieter noch „.json“ an den Teil-Namen an.
        val part = DocumentsContract.createDocument(resolver, parent, "application/octet-stream", BackupFiles.partName(name))
            ?: throw IOException("Datei konnte nicht angelegt werden")
        try {
            writeAll(part, bytes)
        } catch (e: Exception) {
            deleteQuietly(part)
            throw e
        }
        val renamed = try {
            DocumentsContract.renameDocument(resolver, part, name)
        } catch (e: Exception) {
            null
        }
        if (renamed != null) return

        deleteQuietly(part)
        val direct = DocumentsContract.createDocument(resolver, parent, "application/json", name)
            ?: throw IOException("Datei konnte nicht angelegt werden")
        try {
            writeAll(direct, bytes)
        } catch (e: Exception) {
            deleteQuietly(direct)
            throw e
        }
    }

    private fun writeAll(doc: Uri, bytes: ByteArray) {
        // "wt" = leeren und schreiben. close() schreibt bei Cloud-Anbietern
        // erst wirklich – deshalb gehört es in den try-Block (use).
        val out = app.contentResolver.openOutputStream(doc, "wt") ?: throw IOException("Datei nicht beschreibbar")
        out.use {
            it.write(bytes)
            it.flush()
        }
    }

    private fun deleteQuietly(doc: Uri) {
        try {
            DocumentsContract.deleteDocument(app.contentResolver, doc)
        } catch (e: Exception) {
            // Bleibt eine Teil-Datei liegen, räumt sie der nächste Lauf weg.
        }
    }

    /**
     * Löscht ältere Stände DIESES Geräts (es bleiben [BackupFiles.KEEP]) und
     * seine liegen gebliebenen Teil-Dateien. WARUM nur eigene? Liegt der
     * Ordner in der Cloud und sichern zwei Geräte hinein, löschte sonst jedes
     * die Backups des anderen – und eine fremde `.part` kann gerade noch
     * geschrieben werden.
     */
    private fun prune(tree: Uri, keepName: String) {
        try {
            val docs = listDocuments(tree)
            val byName = docs.associateBy { it.name }
            val drop = BackupFiles.toPrune(byName.keys, device) - keepName
            val parts = docs.filter { BackupFiles.isOwnPartName(it.name, device) }
            for (d in drop.mapNotNull(byName::get) + parts) deleteQuietly(d.uri)
        } catch (e: Exception) {
            // Aufräumen ist nicht wichtig genug für eine Fehlermeldung.
            Log.w(TAG, "Alte Backups konnten nicht aufgeräumt werden", e)
        }
    }

    // -----------------------------------------------------------------------
    // Auflisten und Wiederherstellen
    // -----------------------------------------------------------------------

    data class Doc(val uri: Uri, val name: String, val modifiedMs: Long, val size: Long)

    private fun listDocuments(tree: Uri): List<Doc> {
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        val columns = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
            DocumentsContract.Document.COLUMN_SIZE,
        )
        val out = mutableListOf<Doc>()
        app.contentResolver.query(children, columns, null, null, null)?.use { c: Cursor ->
            while (c.moveToNext()) {
                val id = c.getString(0) ?: continue
                val name = c.getString(1) ?: continue
                out += Doc(
                    DocumentsContract.buildDocumentUriUsingTree(tree, id),
                    name,
                    if (c.isNull(2)) 0L else c.getLong(2),
                    if (c.isNull(3)) -1L else c.getLong(3),
                )
            }
        }
        return out
    }

    /** Unsere Backups im Ordner, neueste zuerst. Fremde Dateien erscheinen nicht. */
    fun listBackups(): List<Doc> {
        val tree = folder ?: return emptyList()
        if (!canWrite(tree)) return emptyList()
        val docs = listDocuments(tree).filter { BackupFiles.isBackupName(it.name) }
        return docs.sortedByDescending { it.name }
    }

    /**
     * Spielt das Backup [name] aus dem gewählten Ordner ein.
     *
     * Sicherheit: [name] kommt von der Oberfläche, wird aber nur als
     * SUCHBEGRIFF in der Liste des Ordners benutzt – es wird nie ein Pfad
     * daraus gebaut. Nur Dateien mit unserem Namensmuster kommen in Frage.
     * Die Größe ist begrenzt, und Rust prüft den Inhalt vollständig, bevor es
     * etwas ändert.
     *
     * @return `null` = geklappt, sonst ein Fehlercode.
     */
    fun restore(name: String): String? = synchronized(LOCK) {
        if (!BackupFiles.isBackupName(name)) return@synchronized "not_found"
        val tree = folder ?: return@synchronized "no_folder"
        if (!canWrite(tree)) return@synchronized "folder_missing"
        val doc = try {
            listDocuments(tree).firstOrNull { it.name == name }
        } catch (e: Exception) {
            return@synchronized "folder_missing"
        } ?: return@synchronized "not_found"
        if (doc.size > BackupFiles.MAX_RESTORE_BYTES) return@synchronized "corrupt:too_large"
        if (!NativeCore.ensureInit(app)) return@synchronized "core_unavailable"

        val bytes = try {
            readLimited(doc.uri)
        } catch (e: Exception) {
            Log.w(TAG, "Backup konnte nicht gelesen werden", e)
            return@synchronized "read_failed"
        } ?: return@synchronized "corrupt:too_large"
        val error = NativeCore.backupRestore(bytes)
        if (error == null) {
            // Der eingespielte Stand gilt als „gesichert“; das nächste
            // automatische Backup schreibt trotzdem (Rust hat den
            // Fingerabdruck gelöscht), damit der Ordner aktuell bleibt.
            prefs.edit().remove(KEY_LAST_ERROR).remove(KEY_LAST_ERROR_MS).apply()
        }
        error
    }

    /** Liest höchstens [BackupFiles.MAX_RESTORE_BYTES]; `null` = größer. */
    private fun readLimited(doc: Uri): ByteArray? {
        val input = app.contentResolver.openInputStream(doc) ?: throw IOException("Datei nicht lesbar")
        input.use {
            val out = ByteArrayOutputStream()
            val buf = ByteArray(64 * 1024)
            var total = 0L
            while (true) {
                val n = it.read(buf)
                if (n < 0) break
                total += n
                if (total > BackupFiles.MAX_RESTORE_BYTES) return null
                out.write(buf, 0, n)
            }
            return out.toByteArray()
        }
    }

    /** Anzeigename des Ordners (z. B. „Documents“); `null`, wenn nicht ermittelbar. */
    private fun folderName(tree: Uri): String? = try {
        val doc = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        app.contentResolver.query(doc, arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)
            ?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
    } catch (e: Exception) {
        null
    }

    companion object {
        private const val TAG = "Backup"
        private const val PREFS = "nocturne_backup"
        private const val KEY_TREE = "tree_uri"
        private const val KEY_AUTO = "auto"
        private const val KEY_LAST_OK = "last_ok_ms"
        private const val KEY_LAST_ERROR = "last_error"
        private const val KEY_LAST_ERROR_MS = "last_error_ms"

        /** Eigene Prefs für den Ersatz-Startwert der Gerätekennung (siehe [device]). */
        private const val DEVICE_PREFS = "nocturne_backup_device"
        private const val KEY_DEVICE_SEED = "seed"

        /** Prozessweit: nie zwei Backup-/Wiederherstellungs-Läufe gleichzeitig. */
        private val LOCK = Any()
    }
}
