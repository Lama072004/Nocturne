package io.github.lama072004.nocturne

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.util.Log
import java.util.concurrent.TimeUnit

/**
 * Automatisches Backup einmal am Tag (Roadmap Punkt 7), auch bei
 * geschlossener App.
 *
 * WARUM JobScheduler und nicht WorkManager? JobScheduler ist Teil von Android
 * (ab API 21), braucht also keine neue Abhängigkeit, und kann genau, was wir
 * brauchen: täglich, nur bei ausreichend Akku und Speicher, über Neustarts
 * hinweg (`setPersisted`, dafür ist RECEIVE_BOOT_COMPLETED schon im Manifest).
 * WorkManager wäre nur eine Schicht darüber.
 *
 * AKKU: Kein eigener Timer, kein Dauer-Dienst. Android entscheidet, wann der
 * Auftrag läuft (gebündelt mit anderen, im Wartungsfenster). Hat sich seit dem
 * letzten Backup nichts geändert, endet der Lauf nach einer Datenbank-Abfrage.
 *
 * Der Rust-Kern wird hier wie beim Wiedergabe-Dienst über
 * [NativeCore.ensureInit] eingerichtet – eine Flutter-Oberfläche ist nicht nötig.
 */
class BackupJobService : JobService() {

    override fun onStartJob(params: JobParameters): Boolean {
        // onStartJob läuft auf dem Haupt-Thread; das Backup liest die ganze
        // Datenbank und schreibt eine Datei -> eigener Thread.
        Thread({
            try {
                val error = BackupManager(applicationContext).backup(auto = true)
                if (error != null) Log.w(TAG, "Automatisches Backup fehlgeschlagen: $error")
            } catch (e: Throwable) {
                Log.w(TAG, "Automatisches Backup abgebrochen", e)
            } finally {
                // false: nicht sofort wiederholen. Der nächste Tagestermin
                // kommt ohnehin, und ein Fehler steht in den Einstellungen.
                jobFinished(params, false)
            }
        }, "nocturne-backup").apply {
            isDaemon = true
            start()
        }
        return true
    }

    /**
     * Android bricht den Lauf ab (z. B. Akku wird knapp). Abbrechen lässt sich
     * das Schreiben nicht sauber; die Datei entsteht ohnehin erst unter
     * `.part` und wird nur vollständig umbenannt. `true` = später erneut.
     */
    override fun onStopJob(params: JobParameters): Boolean = true

    companion object {
        private const val TAG = "BackupJob"

        /** Feste Auftragsnummer innerhalb der App. */
        private const val JOB_ID = 0x4E_42_4B // "NBK"

        /**
         * Plant den Tagesauftrag, falls automatisches Backup an ist und ein
         * Ordner gewählt wurde; sonst wird ein geplanter Auftrag entfernt.
         * Ein schon geplanter Auftrag bleibt unverändert (sonst begänne die
         * 24-Stunden-Frist bei jedem App-Start von vorn).
         */
        fun sync(context: Context) {
            val scheduler = context.getSystemService(JobScheduler::class.java) ?: return
            val manager = BackupManager(context)
            if (!manager.autoEnabled || manager.folder == null) {
                scheduler.cancel(JOB_ID)
                return
            }
            if (scheduler.getPendingJob(JOB_ID) != null) return
            val job = JobInfo.Builder(JOB_ID, ComponentName(context, BackupJobService::class.java))
                .setPeriodic(TimeUnit.HOURS.toMillis(24), TimeUnit.HOURS.toMillis(6))
                .setRequiresBatteryNotLow(true)
                .setRequiresStorageNotLow(true)
                .setPersisted(true)
                .build()
            val result = scheduler.schedule(job)
            if (result != JobScheduler.RESULT_SUCCESS) Log.w(TAG, "Backup-Auftrag konnte nicht geplant werden")
        }
    }
}
