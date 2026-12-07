package io.github.lama072004.nocturne

import java.security.MessageDigest
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

/**
 * Reine Regeln rund um die Backup-Dateien im Ordner des Nutzers – ohne
 * Android-Abhängigkeiten, damit sie als Unit-Test prüfbar sind
 * (`BackupFilesTest`). Das eigentliche Lesen/Schreiben macht [BackupManager].
 *
 * Regeln:
 *  - Dateiname `nocturne-backup-JJJJMMTT-HHMMSS-GERÄT.json` in UTC. WARUM UTC?
 *    Die Namen werden als Text sortiert, um die neuesten fünf zu behalten. In
 *    Ortszeit würde eine Zeitumstellung (oder eine Reise) die Reihenfolge
 *    durcheinanderbringen und womöglich das neueste Backup löschen.
 *  - GERÄT ist eine kurze Kennung dieses Geräts ([deviceTag]). WARUM? Der
 *    Ordner kann geteilt sein (Cloud-Ordner, zwei Handys desselben Nutzers).
 *    Ohne Kennung behielte jedes Gerät nur die fünf neuesten Dateien ALLER
 *    Geräte – und löschte so die Backups des anderen. Aufgeräumt werden
 *    deshalb nur Dateien mit der EIGENEN Kennung.
 *  - Alte Namen ohne Kennung (`nocturne-backup-JJJJMMTT-HHMMSS.json`) bleiben
 *    les- und wiederherstellbar, werden aber nie automatisch gelöscht: Man
 *    sieht ihnen nicht an, von welchem Gerät sie stammen.
 *  - Geschrieben wird zuerst unter `<name>.part`; erst die vollständige Datei
 *    bekommt den echten Namen. Eine halbe Datei sieht so nie wie ein Backup aus.
 *    Liegen gebliebene Teil-Dateien werden nur mit eigener Kennung entfernt:
 *    Eine fremde `.part` kann gerade von einem anderen Gerät geschrieben werden.
 *  - Gelöscht werden NUR Dateien, die genau unserem Muster folgen. Alles
 *    andere im Ordner (Fotos, fremde Dateien, umbenannte Kopien) bleibt
 *    unangetastet.
 */
object BackupFiles {
    /** So viele Stände bleiben liegen (Vorgabe der Roadmap). */
    const val KEEP = 5

    const val PART_SUFFIX = ".part"

    /**
     * Mindestabstand zwischen zwei AUTOMATISCHEN Backups. Etwas unter 24 h,
     * weil JobScheduler den Tagesauftrag nicht auf die Minute genau startet:
     * Bei genau 24 h fiele sonst jeder zweite Tag aus.
     */
    const val AUTO_MIN_GAP_MS = 20L * 60 * 60 * 1000

    /** Größere Dateien lesen wir beim Wiederherstellen gar nicht erst ein. */
    const val MAX_RESTORE_BYTES = 256L * 1024 * 1024

    private val stamp: DateTimeFormatter =
        DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss").withZone(ZoneOffset.UTC)

    /** Gerätekennung: genau 8 Kleinbuchstaben-Hex-Zeichen (siehe [deviceTag]). */
    private const val TAG_PATTERN = """[0-9a-f]{8}"""

    /** Lesbar sind neue Namen (mit Kennung) und alte (ohne). */
    private val backupName = Regex("""nocturne-backup-\d{8}-\d{6}(-$TAG_PATTERN)?\.json""")

    /**
     * Kurze, stabile Kennung dieses Geräts aus [seed] (z. B. ANDROID_ID).
     * WARUM gehasht? Der Dateiname landet ggf. in einem Cloud-Ordner; die
     * eigentliche Geräte-ID soll dort nicht auftauchen. 8 Hex-Zeichen
     * genügen, um die paar Geräte eines Nutzers zu unterscheiden.
     */
    fun deviceTag(seed: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest("nocturne-backup:$seed".toByteArray())
        return digest.take(4).joinToString("") { "%02x".format(it) }
    }

    /** Name der neuen Backup-Datei dieses Geräts ([device]) zum Zeitpunkt [nowMs]. */
    fun fileName(nowMs: Long, device: String): String {
        require(Regex(TAG_PATTERN).matches(device)) { "ungültige Gerätekennung" }
        return "nocturne-backup-${stamp.format(Instant.ofEpochMilli(nowMs))}-$device.json"
    }

    fun partName(finalName: String): String = finalName + PART_SUFFIX

    /** Ein Backup (dieses oder eines anderen Geräts, neu oder alt benannt)? */
    fun isBackupName(name: String): Boolean = backupName.matches(name)

    /** Ein Backup, das DIESES Gerät ([device]) geschrieben hat? */
    fun isOwnBackupName(name: String, device: String): Boolean =
        isBackupName(name) && name.endsWith("-$device.json")

    /** Übrig gebliebene Teil-Datei eines abgebrochenen Laufs DIESES Geräts? */
    fun isOwnPartName(name: String, device: String): Boolean =
        name.endsWith(PART_SUFFIX) && isOwnBackupName(name.removeSuffix(PART_SUFFIX), device)

    /** Alle Backups, neueste zuerst. Fremde Namen fallen heraus. */
    fun newestFirst(names: Collection<String>): List<String> =
        names.filter(::isBackupName).sortedDescending()

    /**
     * Welche Backups gelöscht werden sollen, damit von DIESEM Gerät [keep]
     * Stände bleiben. Dateien anderer Geräte und alte Namen ohne Kennung
     * werden nie vorgeschlagen (siehe Kopf der Datei).
     */
    fun toPrune(names: Collection<String>, device: String, keep: Int = KEEP): List<String> =
        newestFirst(names).filter { isOwnBackupName(it, device) }.drop(keep.coerceAtLeast(1))

    /**
     * Soll der automatische Lauf jetzt sichern? Nur wenn das letzte
     * erfolgreiche Backup lange genug her ist. „Nur bei Änderungen“ prüft
     * danach der Rust-Kern (Fingerabdruck des Inhalts).
     */
    fun autoDue(lastOkMs: Long, nowMs: Long): Boolean =
        lastOkMs <= 0 || nowMs < lastOkMs || nowMs - lastOkMs >= AUTO_MIN_GAP_MS

    /**
     * Fehlerart aus einer Ausnahme beim Schreiben: „Speicher voll“ bekommt
     * einen eigenen Hinweis, weil der Nutzer dagegen etwas tun kann.
     */
    fun writeErrorCode(message: String?): String {
        val m = message.orEmpty()
        return if (m.contains("ENOSPC") || m.contains("No space", ignoreCase = true)) "no_space" else "write_failed"
    }
}
