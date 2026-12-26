package art.arcane.prism.mobilenative

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.pm.ServiceInfo
import androidx.core.app.NotificationCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.TimeUnit

/** Hears about every part, result and wait: the upload, and whether it waits for a connection. */
typealias UploadListener = (upload: OutgoingUpload, waiting: Boolean) -> Unit

/**
 * Sends the uploads the page handed over in a WorkManager job, so they go on when the app leaves the
 * screen, is closed or the phone restarts. A notification shows the progress.
 */
object UploadJobs {
    private const val WORK_NAME = "prism-uploads"
    val listeners = CopyOnWriteArraySet<UploadListener>()

    fun outbox(context: Context) = UploadOutbox(File(context.filesDir, "prism-uploads"))

    /** Starts the job now. One that waits for its next try starts over, one that runs stops after its part. */
    fun wake(context: Context) {
        val request = OneTimeWorkRequestBuilder<UploadWorker>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 10, TimeUnit.SECONDS)
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(WORK_NAME, ExistingWorkPolicy.REPLACE, request)
    }

    /** True if something is left for a later try. */
    @Synchronized
    fun run(context: Context, shouldStop: () -> Boolean, onChange: (OutgoingUpload) -> Unit): Boolean {
        val outbox = outbox(context)
        val auth = CarAccount.auth(context)
        val again = UploadEngine(outbox, { auth.session() }).run(shouldStop) { upload ->
            onChange(upload)
            listeners.forEach { it(upload, false) }
        }
        if (again && !shouldStop()) {
            outbox.list().filter { !it.finished && it.refusal == null }.forEach { upload -> listeners.forEach { it(upload, true) } }
        }
        return again
    }
}

class UploadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun getForegroundInfo(): ForegroundInfo = progress(UploadJobs.outbox(applicationContext).list())

    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        try {
            setForeground(getForegroundInfo())
        } catch (_: IllegalStateException) {
            // Android refuses this to a job it started itself. It still gets ten minutes at a time.
        }
        var shown = 0L
        val again = UploadJobs.run(applicationContext, { isStopped }) {
            val now = System.currentTimeMillis()
            if (now - shown > 1000) {
                shown = now
                notifications().notify(NOTIFICATION, progress(UploadJobs.outbox(applicationContext).list()).notification)
            }
        }
        if (again) Result.retry() else Result.success()
    }

    private fun notifications() = applicationContext.getSystemService(NotificationManager::class.java)

    private fun progress(uploads: List<OutgoingUpload>): ForegroundInfo {
        val context = applicationContext
        notifications().createNotificationChannel(
            NotificationChannel(CHANNEL, "Uploads", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
        )
        val active = uploads.filter { it.refusal == null }
        val total = active.sumOf { it.total }
        val sent = active.sumOf { if (it.finished) it.total else it.sent }
        val open = context.packageManager.getLaunchIntentForPackage(context.packageName)
            ?.let { PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_IMMUTABLE) }
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_upload)
            .setContentTitle("Uploading to Prism")
            .setContentText(active.firstOrNull { !it.finished }?.name)
            .setProgress(100, if (total > 0) (100 * sent / total).toInt() else 0, false)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .build()
        return ForegroundInfo(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
    }

    private companion object {
        const val CHANNEL = "prism-uploads"
        const val NOTIFICATION = 4202
    }
}
