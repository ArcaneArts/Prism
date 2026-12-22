package art.arcane.prism.mobilenative

import android.content.Context
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * The pieces of background offline sync that touch Android: where things live, the saved
 * settings and last result, one sync at a time per process, and the WorkManager schedule.
 */
object OfflineSyncRunner {
    private const val PREFS = "prism_offline_sync"
    private const val KEY_SETTINGS = "settings"
    private const val KEY_LAST = "last"
    const val WORK_NAME = "prism-offline-sync"
    private val lock = Any()

    fun vault(context: Context) = OfflineVault(File(context.filesDir, "prism-offline-vault"))
    fun manifest(context: Context) = OfflineManifest(File(context.filesDir, "prism-offline-sync/manifest.json"))
    private fun partialDir(context: Context) = File(context.filesDir, "prism-offline-sync/partial")
    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun settings(context: Context): OfflineSyncSettings? = OfflineSyncSettings.fromJson(prefs(context).getString(KEY_SETTINGS, null))

    fun lastResult(context: Context): JSONObject? = prefs(context).getString(KEY_LAST, null)?.let { runCatching { JSONObject(it) }.getOrNull() }

    /** Saves the settings and (re)schedules or cancels the periodic job to match. */
    fun configure(context: Context, settings: OfflineSyncSettings, handed: List<ManifestEntry>): Unit = synchronized(lock) {
        manifest(context).adopt(handed, vault(context)::contains)
        prefs(context).edit().putString(KEY_SETTINGS, settings.toJson()).apply()
        val wm = WorkManager.getInstance(context)
        val schedule = OfflineSyncSchedule.of(settings)
        if (schedule == null) {
            wm.cancelUniqueWork(WORK_NAME)
            return@synchronized
        }
        val constraints = Constraints.Builder()
            .setRequiredNetworkType(if (schedule.unmeteredOnly) NetworkType.UNMETERED else NetworkType.CONNECTED)
            .setRequiresCharging(schedule.chargingOnly)
            .setRequiresStorageNotLow(schedule.storageNotLow)
            .build()
        val request = PeriodicWorkRequestBuilder<OfflineSyncWorker>(schedule.intervalMinutes, TimeUnit.MINUTES)
            .setConstraints(constraints)
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, schedule.firstBackoffMinutes, TimeUnit.MINUTES)
            .build()
        wm.enqueueUniquePeriodicWork(WORK_NAME, ExistingPeriodicWorkPolicy.UPDATE, request)
    }

    /** One sync, never two at once (a background run and "Sync now" share the vault). */
    fun run(context: Context, shouldStop: () -> Boolean = { false }, onProgress: (String, Int, Int) -> Unit = { _, _, _ -> }): OfflineSyncReport? {
        synchronized(lock) {
            val settings = settings(context) ?: return null
            val auth = CarAccount.auth(context)
            val engine = OfflineSyncEngine({ auth.session() }, vault(context), manifest(context), partialDir(context))
            val report = engine.run(settings.deviceId, shouldStop, onProgress)
            if (report.stoppedReason == OfflineSyncReport.SESSION_CHANGED) {
                prefs(context).edit().remove(KEY_LAST).apply()
                return report
            }
            prefs(context).edit()
                .putString(KEY_LAST, report.toJson().put("finishedAt", System.currentTimeMillis()).toString())
                .apply()
            return report
        }
    }

    /** Logout: drop what the vault held and any half-finished downloads. */
    fun forget(context: Context): Int = synchronized(lock) {
        prefs(context).edit().remove(KEY_SETTINGS).remove(KEY_LAST).apply()
        val removed = vault(context).wipe()
        File(context.filesDir, "prism-offline-sync").deleteRecursively()
        WorkManager.getInstance(context).cancelUniqueWork(WORK_NAME)
        removed
    }
}

/** WorkManager job: runs when its constraints (Wi-Fi, charging, storage) hold, retries with backoff. */
class OfflineSyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        try {
            val report = OfflineSyncRunner.run(applicationContext, shouldStop = { isStopped }) ?: return@withContext Result.success()
            if (report.retry || report.stoppedReason == "stopped") Result.retry() else Result.success()
        } catch (e: TransientSyncException) {
            Result.retry()
        } catch (e: Exception) {
            Result.failure()
        }
    }
}
