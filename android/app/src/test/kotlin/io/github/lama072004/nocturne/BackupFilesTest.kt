package io.github.lama072004.nocturne

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Tests der reinen Backup-Regeln (Roadmap Punkt 7): Dateinamen, Behalten der
 * letzten fünf Stände, nur eigene Dateien anfassen, Tagesabstand.
 */
class BackupFilesTest {

    private val me = BackupFiles.deviceTag("android-id-1")
    private val other = BackupFiles.deviceTag("android-id-2")

    @Test
    fun namesAreSortableUtcStampsWithDeviceTag() {
        assertEquals(8, me.length)
        assertEquals("gleicher Startwert -> gleiche Kennung", me, BackupFiles.deviceTag("android-id-1"))
        assertNotEquals(me, other)
        // 2026-12-07 14:30:05 UTC
        val name = BackupFiles.fileName(1796653805000L, me)
        assertEquals("nocturne-backup-20261207-143005-$me.json", name)
        assertTrue(BackupFiles.isBackupName(name))
        assertTrue(BackupFiles.isOwnBackupName(name, me))
        assertFalse(BackupFiles.isOwnBackupName(name, other))
        assertFalse(BackupFiles.isBackupName(BackupFiles.partName(name)))
        assertTrue(BackupFiles.isOwnPartName(BackupFiles.partName(name), me))
        assertFalse(BackupFiles.isOwnPartName(BackupFiles.partName(name), other))
        // Alte Namen ohne Kennung bleiben lesbar (Liste, Wiederherstellen) …
        assertTrue(BackupFiles.isBackupName("nocturne-backup-20261207-143005.json"))
        // … gelten aber nie als "eigene" (Herkunft unbekannt).
        assertFalse(BackupFiles.isOwnBackupName("nocturne-backup-20261207-143005.json", me))
    }

    /** Regressionstest: Zwei Geräte sichern in denselben Ordner. */
    @Test
    fun otherDevicesFilesAreNeverPruned() {
        val mine = (1..7).map { BackupFiles.fileName(1796653805000L + it * 86_400_000L, me) }
        val theirs = (1..7).map { BackupFiles.fileName(1796653805000L + it * 86_400_000L + 1_000, other) }
        val legacy = listOf("nocturne-backup-20200101-000000.json", "nocturne-backup-20200102-000000.json")
        val pruned = BackupFiles.toPrune(mine + theirs + legacy, me)
        // Von MEINEN sieben bleiben die fünf neuesten; fremde und alte nie.
        assertEquals(mine.take(2).reversed(), pruned)
        // Eine fremde Teil-Datei (vielleicht gerade im Schreiben) ist nicht meine.
        assertFalse(BackupFiles.isOwnPartName(BackupFiles.partName(theirs[0]), me))
        assertFalse(BackupFiles.isOwnPartName("nocturne-backup-20200101-000000.json.part", me))
    }

    @Test
    fun foreignFilesAreNeverPruned() {
        val names = listOf(
            "urlaub.jpg",
            "nocturne-backup-20260101-000000.json (1)",
            "../nocturne-backup-20200101-000000.json",
            "nocturne-backup-20200101-000000.json.part",
            "Nocturne-Backup-20200101-000000.json",
        )
        assertEquals(emptyList<String>(), BackupFiles.toPrune(names, me, keep = 1))
    }

    @Test
    fun keepsTheFiveNewest() {
        val names = (1..8).map { "nocturne-backup-2026120$it-120000-$me.json" }.shuffled() + "notiz.txt"
        val pruned = BackupFiles.toPrune(names, me)
        assertEquals(
            listOf(
                "nocturne-backup-20261203-120000-$me.json",
                "nocturne-backup-20261202-120000-$me.json",
                "nocturne-backup-20261201-120000-$me.json",
            ),
            pruned,
        )
        assertEquals("nocturne-backup-20261208-120000-$me.json", BackupFiles.newestFirst(names).first())
        // Weniger als fünf: nichts löschen.
        assertEquals(emptyList<String>(), BackupFiles.toPrune(names.take(3), me))
    }

    @Test
    fun automaticBackupAtMostDaily() {
        val hour = 60L * 60 * 1000
        val now = 1_000_000L * hour
        assertTrue(BackupFiles.autoDue(0, now))
        assertFalse(BackupFiles.autoDue(now - 2 * hour, now))
        assertTrue(BackupFiles.autoDue(now - 23 * hour, now))
        // Uhr zurückgestellt: lieber sichern als nie wieder.
        assertTrue(BackupFiles.autoDue(now + hour, now))
    }

    @Test
    fun noSpaceGetsItsOwnCode() {
        assertEquals("no_space", BackupFiles.writeErrorCode("write failed: ENOSPC (No space left on device)"))
        assertEquals("write_failed", BackupFiles.writeErrorCode("Permission denied"))
        assertEquals("write_failed", BackupFiles.writeErrorCode(null))
    }
}
