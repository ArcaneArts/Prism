package art.arcane.prism.mobilenative

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

/**
 * Background offline sync: makes the vault match the worker's plan
 * (`GET /api/v1/offline/plan?device_id=`) without the app open, the same way the web layer's
 * `reconcile` does (removals first, then downloads in plan order, then a holdings report). Plain
 * Kotlin with no Android types: WorkManager runs it, and the JVM tests drive it against a
 * stand-in worker.
 */

/** What the user chose in Settings → Offline for this device. */
data class OfflineSyncSettings(
    val enabled: Boolean,
    val deviceId: String,
    val wifiOnly: Boolean = true,
    val chargingOnly: Boolean = false,
) {
    fun toJson(): String = JSONObject()
        .put("enabled", enabled).put("deviceId", deviceId).put("wifiOnly", wifiOnly).put("chargingOnly", chargingOnly)
        .toString()

    companion object {
        fun fromJson(json: String?): OfflineSyncSettings? = json?.let {
            runCatching {
                val o = JSONObject(it)
                OfflineSyncSettings(o.getBoolean("enabled"), o.getString("deviceId"), o.optBoolean("wifiOnly", true), o.optBoolean("chargingOnly", false))
            }.getOrNull()
        }
    }
}

/** When background runs may happen, from the settings; WorkManager and BGTaskScheduler map it. */
data class OfflineSyncSchedule(
    val unmeteredOnly: Boolean,
    val chargingOnly: Boolean,
    val storageNotLow: Boolean,
    val intervalMinutes: Long,
    val firstBackoffMinutes: Long,
) {
    companion object {
        fun of(settings: OfflineSyncSettings): OfflineSyncSchedule? =
            if (!settings.enabled) null
            else OfflineSyncSchedule(settings.wifiOnly, settings.chargingOnly, storageNotLow = true, intervalMinutes = 6 * 60, firstBackoffMinutes = 1)
    }
}

/** One vault file and the plan entry it came from. */
data class ManifestEntry(val mediaFileId: String, val sourceObjectId: String, val bytes: Long)

/**
 * Which media files the vault holds (the vault itself stores by source object). A JSON file next
 * to the vault, so background runs and "Sync now" see the same thing.
 */
class OfflineManifest(private val file: File) {
    @Synchronized
    fun list(): List<ManifestEntry> {
        if (!file.isFile) return emptyList()
        return runCatching {
            val arr = JSONArray(file.readText())
            (0 until arr.length()).map {
                val o = arr.getJSONObject(it)
                ManifestEntry(o.getString("mediaFileId"), o.getString("sourceObjectId"), o.getLong("bytes"))
            }
        }.getOrDefault(emptyList())
    }

    @Synchronized
    fun put(entry: ManifestEntry) = write(list().filter { it.mediaFileId != entry.mediaFileId } + entry)

    @Synchronized
    fun remove(mediaFileId: String) = write(list().filter { it.mediaFileId != mediaFileId })

    /** Adds entries the app's web layer recorded before background sync existed. */
    @Synchronized
    fun adopt(entries: List<ManifestEntry>, present: (ManifestEntry) -> Boolean) {
        val known = list().map { it.mediaFileId }.toSet()
        val added = entries.filter { it.mediaFileId !in known && present(it) }
        if (added.isNotEmpty()) write(list() + added)
    }

    private fun write(entries: List<ManifestEntry>) {
        file.parentFile?.mkdirs()
        val arr = JSONArray()
        entries.forEach { arr.put(JSONObject().put("mediaFileId", it.mediaFileId).put("sourceObjectId", it.sourceObjectId).put("bytes", it.bytes)) }
        val tmp = File(file.path + ".tmp")
        tmp.writeText(arr.toString())
        if (!tmp.renameTo(file)) throw IOException("couldn't save the offline manifest")
    }
}

data class PlannedOfflineFile(val mediaFileId: String, val itemId: String, val title: String, val sizeBytes: Long, val encrypted: Boolean)

data class OfflineSyncFailure(val mediaFileId: String, val title: String, val error: String)

data class OfflineSyncReport(
    val downloaded: List<String>,
    val removed: List<String>,
    val failed: List<OfflineSyncFailure>,
    val heldFiles: Int,
    val heldBytes: Long,
    /** Why the run ended early ("stopped", "not signed in"), or null when it finished. */
    val stoppedReason: String?,
    /** A download hit a network or server error; its partial download waits for the next run. */
    val retry: Boolean,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("downloaded", JSONArray(downloaded))
        .put("removed", JSONArray(removed))
        .put("failed", JSONArray(failed.map { JSONObject().put("mediaFileId", it.mediaFileId).put("title", it.title).put("error", it.error) }))
        .put("heldFiles", heldFiles)
        .put("heldBytes", heldBytes)
        .put("stoppedReason", stoppedReason ?: JSONObject.NULL)
        .put("retry", retry)
}

/** A network or server problem worth retrying later (as opposed to "this file can't be stored"). */
class TransientSyncException(message: String, cause: Throwable? = null) : IOException(message, cause)

class OfflineSyncEngine(
    private val session: () -> CarSession?,
    private val vault: OfflineVault,
    private val manifest: OfflineManifest,
    /** Where ciphertext waits between runs, so an interrupted download resumes. */
    private val partialDir: File,
    private val freeBytes: () -> Long = { partialDir.usableSpace },
    private val timeoutMs: Int = 30_000,
) {
    /**
     * One sync. Throws [TransientSyncException] when the plan or the report can't reach the
     * worker; per-file problems land in the report.
     */
    fun run(deviceId: String, shouldStop: () -> Boolean = { false }, onProgress: (String, Int, Int) -> Unit = { _, _, _ -> }): OfflineSyncReport {
        val s = session() ?: return report(emptyList(), emptyList(), emptyList(), "not signed in", false)
        val plan = planFiles(s, deviceId)
        val wanted = plan.map { it.mediaFileId }.toSet()
        val removed = mutableListOf<String>()
        for (entry in manifest.list().filter { it.mediaFileId !in wanted }) {
            if (shouldStop()) return finish(s, deviceId, emptyList(), removed, emptyList(), "stopped", false)
            vault.remove(entry.sourceObjectId)
            manifest.remove(entry.mediaFileId)
            removed += entry.mediaFileId
        }
        val held = manifest.list().map { it.mediaFileId }.toSet()
        val todo = plan.filter { it.mediaFileId !in held }.distinctBy { it.mediaFileId }
        val downloaded = mutableListOf<String>()
        val failed = mutableListOf<OfflineSyncFailure>()
        var retry = false
        for ((i, file) in todo.withIndex()) {
            if (shouldStop()) return finish(s, deviceId, downloaded, removed, failed, "stopped", retry)
            onProgress(file.title, i, todo.size)
            try {
                download(file, shouldStop)
                downloaded += file.mediaFileId
            } catch (e: StoppedException) {
                return finish(s, deviceId, downloaded, removed, failed, "stopped", retry)
            } catch (e: TransientSyncException) {
                retry = true
                failed += OfflineSyncFailure(file.mediaFileId, file.title, e.message ?: "network error")
            } catch (e: Exception) {
                failed += OfflineSyncFailure(file.mediaFileId, file.title, e.message ?: e.toString())
            }
        }
        return finish(s, deviceId, downloaded, removed, failed, null, retry)
    }

    private class StoppedException : Exception("stopped")

    private fun finish(
        s: CarSession,
        deviceId: String,
        downloaded: List<String>,
        removed: List<String>,
        failed: List<OfflineSyncFailure>,
        stopped: String?,
        retry: Boolean,
    ): OfflineSyncReport {
        val files = JSONArray()
        manifest.list().forEach { files.put(JSONObject().put("media_file_id", it.mediaFileId).put("size_bytes", it.bytes)) }
        call(s, "POST", "/api/v1/offline/devices/${enc(deviceId)}/report", JSONObject().put("files", files))
        return report(downloaded, removed, failed, stopped, retry)
    }

    private fun report(downloaded: List<String>, removed: List<String>, failed: List<OfflineSyncFailure>, stopped: String?, retry: Boolean): OfflineSyncReport {
        val held = manifest.list()
        return OfflineSyncReport(downloaded, removed, failed, held.size, held.sumOf { it.bytes }, stopped, retry)
    }

    private fun planFiles(s: CarSession, deviceId: String): List<PlannedOfflineFile> {
        val plan = call(s, "GET", "/api/v1/offline/plan?device_id=${enc(deviceId)}", null)
        val arr = plan.getJSONArray("files")
        return (0 until arr.length()).map {
            val f = arr.getJSONObject(it)
            PlannedOfflineFile(f.getString("media_file_id"), f.getString("item_id"), f.getString("title"), f.getLong("size_bytes"), f.optBoolean("encrypted"))
        }
    }

    private fun download(file: PlannedOfflineFile, shouldStop: () -> Boolean) {
        val s = session() ?: throw TransientSyncException("not signed in")
        val req = JSONObject()
            .put("item_id", file.itemId)
            .put("media_file_id", file.mediaFileId)
            .put("start_position_ms", JSONObject.NULL)
            .put("audio_stream_index", JSONObject.NULL)
            .put("subtitle_stream_index", JSONObject.NULL)
            .put("capabilities", CarPlaybackClient.CAPABILITIES)
        val res = call(s, "POST", "/api/v1/playback/session", req)
        val dec = res.optJSONObject("decryption")
        if (res.optString("delivery") != "s3_direct" || dec == null) {
            throw IllegalStateException("\"${file.title}\" isn't on encrypted S3, and this device's offline vault only stores encrypted S3 files")
        }
        val params = DecryptionParams.fromMap(dec.keys().asSequence().associateWith { if (dec.isNull(it)) null else dec.get(it) })
        // Ciphertext waits in the partial file; the decrypted copy needs as much again.
        val partial = File(partialDir, params.vaultFileName + ".enc.part")
        val need = (params.ciphertextSize - partial.length().coerceAtMost(params.ciphertextSize)) + params.plaintextSize
        if (need > freeBytes()) throw IllegalStateException("Not enough space on this device for \"${file.title}\"")
        fetchCiphertext(res.getString("stream_url"), params, partial, shouldStop)
        val fileKey = params.fileKey()
        val target = vault.fileFor(params)
        val decrypting = File(target.path + ".part")
        try {
            vault.directory.mkdirs()
            val written = PrismCrypt.decryptFile(fileKey, partial, decrypting)
            if (written != params.plaintextSize) throw PrismCryptException("decrypted $written bytes, expected ${params.plaintextSize}")
            target.delete()
            if (!decrypting.renameTo(target)) throw IOException("couldn't finish the vault file")
        } catch (e: PrismCryptException) {
            // Bad ciphertext won't get better by resuming: start over next time.
            partial.delete()
            throw e
        } finally {
            decrypting.delete()
        }
        partial.delete()
        manifest.put(ManifestEntry(file.mediaFileId, params.sourceObjectId, file.sizeBytes))
    }

    /** Appends to `partial` from where it stopped (`Range: bytes=<have>-`). */
    private fun fetchCiphertext(url: String, params: DecryptionParams, partial: File, shouldStop: () -> Boolean) {
        partialDir.mkdirs()
        if (partial.length() > params.ciphertextSize) partial.delete()
        if (partial.length() == params.ciphertextSize) return
        val have = partial.length()
        val conn = URL(url).openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.useCaches = false
            if (have > 0) conn.setRequestProperty("Range", "bytes=$have-")
            val status = try { conn.responseCode } catch (e: IOException) { throw TransientSyncException(e.message ?: "network error", e) }
            val append = when {
                status == 206 && have > 0 -> true
                status == 200 -> false
                status == 416 && have > 0 -> { partial.delete(); throw TransientSyncException("the download didn't match; starting over") }
                status >= 500 || status == 403 -> throw TransientSyncException("storage answered $status")
                else -> throw IOException("storage answered $status")
            }
            try {
                conn.inputStream.use { ins ->
                    FileOutputStream(partial, append).use { out ->
                        val buf = ByteArray(256 * 1024)
                        while (true) {
                            if (shouldStop()) throw StoppedException()
                            val n = ins.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                        }
                        out.fd.sync()
                    }
                }
            } catch (e: IOException) {
                throw TransientSyncException(e.message ?: "the download was interrupted", e)
            }
            if (partial.length() != params.ciphertextSize) {
                throw TransientSyncException("the download stopped at ${partial.length()} of ${params.ciphertextSize} bytes")
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun call(s: CarSession, method: String, path: String, body: JSONObject?): JSONObject {
        val conn = URL(s.baseUrl.trimEnd('/') + path).openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.requestMethod = method
            conn.setRequestProperty("Authorization", "Bearer ${s.accessToken}")
            conn.setRequestProperty("Accept", "application/json")
            if (body != null) {
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json")
                conn.outputStream.use { it.write(body.toString().toByteArray()) }
            }
            val status = try { conn.responseCode } catch (e: IOException) { throw TransientSyncException(e.message ?: "Prism is unreachable", e) }
            val text = (if (status in 200..299) conn.inputStream else conn.errorStream)?.bufferedReader()?.use { it.readText() }.orEmpty()
            if (status == 401) throw TransientSyncException("Prism refused the background session")
            if (status >= 500) throw TransientSyncException("Prism answered $status")
            if (status !in 200..299) {
                val message = runCatching { JSONObject(text).optString("message") }.getOrNull()
                throw IOException(message?.takeIf { it.isNotEmpty() } ?: "Prism answered $status")
            }
            return if (text.isBlank()) JSONObject() else JSONObject(text)
        } finally {
            conn.disconnect()
        }
    }

    private fun enc(s: String) = URLEncoder.encode(s, "UTF-8")
}
