package art.arcane.prism.mobilenative

import android.content.Context
import androidx.work.CoroutineWorker
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/** WorkManager upload (Import All from the device) that survives app backgrounding and process death. */
class BackgroundUploadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    companion object {
        const val KEY_URL = "url"
        const val KEY_METHOD = "method"
        const val KEY_HEADERS = "headers"
        const val KEY_FILE = "filePath"
        const val KEY_SENT = "bytesSent"
        const val KEY_TOTAL = "totalBytes"
        const val KEY_HTTP = "httpStatus"
        const val KEY_ERROR = "error"
    }

    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        val file = File(inputData.getString(KEY_FILE) ?: return@withContext Result.failure(workDataOf(KEY_ERROR to "missing file")))
        if (!file.isFile) return@withContext Result.failure(workDataOf(KEY_ERROR to "file not readable: ${file.path}"))
        val total = file.length()
        val conn = URL(inputData.getString(KEY_URL)).openConnection() as HttpURLConnection
        try {
            conn.requestMethod = inputData.getString(KEY_METHOD) ?: "PUT"
            conn.doOutput = true
            conn.setFixedLengthStreamingMode(total)
            conn.connectTimeout = 30_000
            conn.readTimeout = 120_000
            inputData.getString(KEY_HEADERS)?.let { json ->
                val obj = JSONObject(json)
                for (k in obj.keys()) conn.setRequestProperty(k, obj.getString(k))
            }
            var sent = 0L
            var lastReported = 0L
            file.inputStream().use { ins ->
                conn.outputStream.use { out ->
                    val buf = ByteArray(256 * 1024)
                    while (true) {
                        if (isStopped) return@withContext Result.failure(workDataOf(KEY_ERROR to "cancelled"))
                        val n = ins.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n)
                        sent += n
                        if (sent - lastReported >= 1_048_576 || sent == total) {
                            lastReported = sent
                            setProgress(workDataOf(KEY_SENT to sent, KEY_TOTAL to total))
                        }
                    }
                }
            }
            val status = conn.responseCode
            val out = workDataOf(KEY_SENT to sent, KEY_TOTAL to total, KEY_HTTP to status)
            if (status in 200..299) Result.success(out)
            else if (status >= 500) Result.retry()
            else Result.failure(workDataOf(KEY_SENT to sent, KEY_TOTAL to total, KEY_HTTP to status, KEY_ERROR to "HTTP $status"))
        } catch (e: java.io.IOException) {
            if (runAttemptCount < 5) Result.retry() else Result.failure(workDataOf(KEY_ERROR to (e.message ?: "I/O error")))
        } finally {
            conn.disconnect()
        }
    }
}
