package art.arcane.prism.mobilenative

import androidx.lifecycle.Observer
import androidx.work.Constraints
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkInfo
import androidx.work.WorkManager
import androidx.work.workDataOf
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/** Capacitor bridge for Prism Mobile (Android). JS name: `PrismNative`. */
@CapacitorPlugin(name = "PrismNative")
class PrismNativePlugin : Plugin() {
    private lateinit var vault: OfflineVault
    private lateinit var loopback: LoopbackDecryptServer
    private lateinit var keystore: KeystoreManager
    private val io: ExecutorService = Executors.newCachedThreadPool { r -> Thread(r, "prism-native-io").apply { isDaemon = true } }

    override fun load() {
        val dir = File(context.filesDir, "prism-offline-vault")
        vault = OfflineVault(dir)
        loopback = LoopbackDecryptServer(vaultLookup = { vault.existingCopy(it) })
        keystore = KeystoreManager(context)
        BackgroundAudioService.commandListener = BackgroundAudioService.CommandListener { action, interval, position ->
            val data = JSObject().put("action", action)
            interval?.let { data.put("intervalSeconds", it) }
            position?.let { data.put("positionMs", it) }
            notifyListeners("remoteCommand", data)
        }
        // Android Auto picked something: the web player plays the queue.
        CarBridge.playListener = CarBridge.PlayListener { payload ->
            notifyListeners("remoteCommand", JSObject.fromJSONObject(payload))
        }
    }

    override fun handleOnDestroy() {
        BackgroundAudioService.commandListener = null
        CarBridge.playListener = null
        loopback.stop()
        io.shutdownNow()
        super.handleOnDestroy()
    }

    private inline fun background(call: PluginCall, code: String, crossinline body: () -> Unit) {
        io.execute {
            try {
                body()
            } catch (e: Exception) {
                call.reject(e.message ?: e.toString(), code, e)
            }
        }
    }

    private fun decryptionParams(call: PluginCall): DecryptionParams? {
        val obj = call.getObject("decryption") ?: run {
            call.reject("decryption params are required", "INVALID_ARGUMENT")
            return null
        }
        val map = HashMap<String, Any?>()
        for (k in obj.keys()) map[k] = obj.opt(k)
        return try {
            DecryptionParams.fromMap(map)
        } catch (e: Exception) {
            call.reject("Invalid decryption params: ${e.message}", "INVALID_ARGUMENT", e)
            null
        }
    }

    // ---- Loopback decryptor -------------------------------------------------------------------

    @PluginMethod
    fun startLoopback(call: PluginCall) = background(call, "LOOPBACK_START") {
        call.resolve(JSObject().put("port", loopback.start()))
    }

    @PluginMethod
    fun registerEncryptedStream(call: PluginCall) {
        val url = call.getString("presignedUrl") ?: return call.reject("presignedUrl is required", "INVALID_ARGUMENT")
        val params = decryptionParams(call) ?: return
        val contentType = call.getString("contentType") ?: "application/octet-stream"
        background(call, "LOOPBACK_REGISTER") {
            loopback.start()
            call.resolve(JSObject().put("url", loopback.register(url, params, contentType)))
        }
    }

    // ---- Offline vault ------------------------------------------------------------------------

    @PluginMethod
    fun downloadOfflineDecrypted(call: PluginCall) {
        val url = call.getString("presignedUrl") ?: return call.reject("presignedUrl is required", "INVALID_ARGUMENT")
        val params = decryptionParams(call) ?: return
        background(call, "OFFLINE_DOWNLOAD") {
            val file = vault.download(url, params, context.cacheDir)
            call.resolve(JSObject().put("path", file.absolutePath).put("sizeBytes", file.length()))
        }
    }

    @PluginMethod
    fun hasOfflineCopy(call: PluginCall) {
        val id = call.getString("sourceObjectId") ?: return call.reject("sourceObjectId is required", "INVALID_ARGUMENT")
        val file = vault.fileForSourceObjectId(id)
        call.resolve(JSObject().put("available", file.isFile).put("path", if (file.isFile) file.absolutePath else JSONObject.NULL))
    }

    @PluginMethod
    fun removeOfflineCopy(call: PluginCall) {
        val id = call.getString("sourceObjectId") ?: return call.reject("sourceObjectId is required", "INVALID_ARGUMENT")
        background(call, "OFFLINE_REMOVE") {
            vault.remove(id)
            call.resolve()
        }
    }

    @PluginMethod
    fun wipeOfflineVault(call: PluginCall) = background(call, "OFFLINE_WIPE") {
        val removed = vault.wipe()
        OfflineSyncRunner.forget(context)
        call.resolve(JSObject().put("removedFiles", removed))
    }

    // ---- Background offline sync (WorkManager) -----------------------------------------------

    /**
     * Saves this device's background sync settings and (re)schedules the job. `manifest` hands over
     * what the web layer's vault manifest already records, so those files aren't fetched again.
     */
    @PluginMethod
    fun configureOfflineSync(call: PluginCall) {
        val deviceId = call.getString("deviceId") ?: return call.reject("deviceId is required", "INVALID_ARGUMENT")
        val settings = OfflineSyncSettings(
            enabled = call.getBoolean("enabled") ?: false,
            deviceId = deviceId,
            wifiOnly = call.getBoolean("wifiOnly") ?: true,
            chargingOnly = call.getBoolean("chargingOnly") ?: false,
        )
        val handed = call.getArray("manifest")?.let { arr ->
            (0 until arr.length()).mapNotNull { i ->
                val o = arr.optJSONObject(i) ?: return@mapNotNull null
                ManifestEntry(o.optString("mediaFileId"), o.optString("sourceObjectId"), o.optLong("bytes"))
                    .takeIf { it.mediaFileId.isNotEmpty() && it.sourceObjectId.isNotEmpty() }
            }
        }.orEmpty()
        background(call, "OFFLINE_SYNC_CONFIG") {
            OfflineSyncRunner.manifest(context).adopt(handed) { vault.fileForSourceObjectId(it.sourceObjectId).isFile }
            OfflineSyncRunner.configure(context, settings)
            call.resolve(offlineSyncStatus())
        }
    }

    @PluginMethod
    fun getOfflineSyncStatus(call: PluginCall) = background(call, "OFFLINE_SYNC_STATUS") {
        call.resolve(offlineSyncStatus())
    }

    /** Syncs now, in the foreground, reporting each file as `offlineSyncProgress`. */
    @PluginMethod
    fun runOfflineSync(call: PluginCall) = background(call, "OFFLINE_SYNC") {
        val report = OfflineSyncRunner.run(context, onProgress = { title, index, total ->
            notifyListeners("offlineSyncProgress", JSObject().put("title", title).put("index", index).put("total", total))
        }) ?: return@background call.reject("Background sync isn't set up on this device yet", "OFFLINE_SYNC_UNCONFIGURED")
        call.resolve(JSObject.fromJSONObject(report.toJson()))
    }

    private fun offlineSyncStatus(): JSObject {
        val s = OfflineSyncRunner.settings(context)
        val out = JSObject()
            .put("enabled", s?.enabled ?: false)
            .put("wifiOnly", s?.wifiOnly ?: true)
            .put("chargingOnly", s?.chargingOnly ?: false)
            .put("deviceId", s?.deviceId ?: JSONObject.NULL)
            .put("held", JSONArray(OfflineSyncRunner.manifest(context).list().map {
                JSONObject().put("mediaFileId", it.mediaFileId).put("sourceObjectId", it.sourceObjectId).put("bytes", it.bytes)
            }))
        out.put("last", OfflineSyncRunner.lastResult(context) ?: JSONObject.NULL)
        return out
    }

    @PluginMethod
    fun offlineVaultUsage(call: PluginCall) = background(call, "OFFLINE_USAGE") {
        val (files, bytes) = vault.usage()
        call.resolve(JSObject().put("files", files).put("bytes", bytes))
    }

    // ---- Keystore-backed secure storage -------------------------------------------------------

    @PluginMethod
    fun secureGet(call: PluginCall) {
        val key = call.getString("key") ?: return call.reject("key is required", "INVALID_ARGUMENT")
        background(call, "KEYSTORE") { call.resolve(JSObject().put("value", keystore.get(key) ?: JSONObject.NULL)) }
    }

    @PluginMethod
    fun secureSet(call: PluginCall) {
        val key = call.getString("key") ?: return call.reject("key is required", "INVALID_ARGUMENT")
        val value = call.getString("value") ?: return call.reject("value is required", "INVALID_ARGUMENT")
        background(call, "KEYSTORE") {
            keystore.set(key, value)
            call.resolve()
        }
    }

    @PluginMethod
    fun secureDelete(call: PluginCall) {
        val key = call.getString("key") ?: return call.reject("key is required", "INVALID_ARGUMENT")
        keystore.delete(key)
        call.resolve()
    }

    @PluginMethod
    fun secureClear(call: PluginCall) {
        keystore.clear()
        call.resolve()
    }

    // ---- Background audio / MediaSession ------------------------------------------------------

    @PluginMethod
    fun updateNowPlaying(call: PluginCall) {
        val title = call.getString("title") ?: return call.reject("title is required", "INVALID_ARGUMENT")
        val info = BackgroundAudioService.NowPlaying(
            title = title,
            artist = call.getString("artist"),
            album = call.getString("album"),
            artworkUrl = call.getString("artworkUrl"),
            durationMs = call.getDouble("durationMs")?.toLong(),
            positionMs = call.getDouble("positionMs")?.toLong(),
            playbackRate = call.getDouble("playbackRate")?.toFloat() ?: 1f,
            playing = call.getBoolean("playing", false) == true,
            spokenWord = call.getBoolean("spokenWord", false) == true,
        )
        try {
            BackgroundAudioService.update(context, info)
            call.resolve()
        } catch (e: Exception) {
            call.reject("Failed to update Now Playing: ${e.message}", "NOW_PLAYING", e)
        }
    }

    @PluginMethod
    fun clearNowPlaying(call: PluginCall) {
        BackgroundAudioService.clear(context)
        call.resolve()
    }

    // ---- Android Auto ------------------------------------------------------------------------

    /** The worker, token and offline device the car browses as; the web layer keeps it fresh. */
    @PluginMethod
    fun setCarSession(call: PluginCall) {
        val baseUrl = call.getString("baseUrl") ?: return call.reject("baseUrl is required", "INVALID_ARGUMENT")
        val token = call.getString("accessToken") ?: return call.reject("accessToken is required", "INVALID_ARGUMENT")
        CarBridge.session = CarSession(baseUrl, token, call.getString("deviceId"))
        call.resolve()
    }

    /** Signs out of the car's own session too (on a background thread; it calls the worker). */
    @PluginMethod
    fun clearCarSession(call: PluginCall) {
        CarBridge.session = null
        CarBridge.onAccountChange?.invoke()
        background(call, "CAR_SIGN_OUT") {
            CarAccount.auth(context).signOut()
            CarBridge.onAccountChange?.invoke()
            call.resolve()
        }
    }

    /** Which account and profile the car's own session belongs to (`null` when none). */
    @PluginMethod
    fun getCarLink(call: PluginCall) = background(call, "CAR_LINK") {
        call.resolve(JSObject().put("linkKey", CarAccount.auth(context).linkKey() ?: JSONObject.NULL))
    }

    /**
     * Takes the session the web layer minted for the car (`POST /api/v1/auth/companion`), so
     * Android Auto browses and plays with the app closed. Replaces (and signs out) any earlier one.
     */
    @PluginMethod
    fun setCarCredentials(call: PluginCall) {
        val baseUrl = call.getString("baseUrl") ?: return call.reject("baseUrl is required", "INVALID_ARGUMENT")
        val refresh = call.getString("refreshToken") ?: return call.reject("refreshToken is required", "INVALID_ARGUMENT")
        val access = call.getString("accessToken") ?: return call.reject("accessToken is required", "INVALID_ARGUMENT")
        val linkKey = call.getString("linkKey") ?: return call.reject("linkKey is required", "INVALID_ARGUMENT")
        val expires = call.getInt("expiresInSecs") ?: 900
        val creds = CarCredentials(baseUrl, refresh, call.getString("deviceId"), linkKey)
        CarBridge.onAccountChange?.invoke()
        background(call, "CAR_LINK") {
            CarAccount.auth(context).link(creds, access, expires.toLong())
            CarBridge.onAccountChange?.invoke()
            call.resolve()
        }
    }

    // ---- Background uploads (WorkManager) -----------------------------------------------------

    @PluginMethod
    fun enqueueBackgroundUpload(call: PluginCall) {
        val url = call.getString("url") ?: return call.reject("url is required", "INVALID_ARGUMENT")
        val rawPath = call.getString("filePath") ?: return call.reject("filePath is required", "INVALID_ARGUMENT")
        val path = rawPath.removePrefix("file://")
        if (!File(path).isFile) return call.reject("file not readable: $path", "UPLOAD_ENQUEUE")
        val headers = JSONObject()
        call.getObject("headers")?.let { h -> for (k in h.keys()) headers.put(k, h.getString(k)) }
        val request = OneTimeWorkRequestBuilder<BackgroundUploadWorker>()
            .setInputData(
                workDataOf(
                    BackgroundUploadWorker.KEY_URL to url,
                    BackgroundUploadWorker.KEY_METHOD to (call.getString("method") ?: "PUT"),
                    BackgroundUploadWorker.KEY_HEADERS to headers.toString(),
                    BackgroundUploadWorker.KEY_FILE to path,
                ),
            )
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .addTag("prism-upload")
            .build()
        val wm = WorkManager.getInstance(context)
        wm.enqueue(request)
        val total = File(path).length()
        bridge.executeOnMainThread {
            val live = wm.getWorkInfoByIdLiveData(request.id)
            live.observeForever(object : Observer<WorkInfo?> {
                override fun onChanged(value: WorkInfo?) {
                    val info = value ?: return
                    notifyListeners("backgroundUpload", statusJson(info, total))
                    if (info.state.isFinished) live.removeObserver(this)
                }
            })
        }
        call.resolve(JSObject().put("id", request.id.toString()))
    }

    @PluginMethod
    fun getBackgroundUpload(call: PluginCall) {
        val id = call.getString("id") ?: return call.reject("id is required", "INVALID_ARGUMENT")
        background(call, "NOT_FOUND") {
            val info = WorkManager.getInstance(context).getWorkInfoById(UUID.fromString(id)).get()
                ?: return@background call.reject("unknown upload $id", "NOT_FOUND")
            call.resolve(statusJson(info, info.progress.getLong(BackgroundUploadWorker.KEY_TOTAL, 0)))
        }
    }

    private fun statusJson(info: WorkInfo, fallbackTotal: Long): JSObject {
        val data = if (info.state.isFinished) info.outputData else info.progress
        val state = when (info.state) {
            WorkInfo.State.ENQUEUED, WorkInfo.State.BLOCKED -> "queued"
            WorkInfo.State.RUNNING -> "running"
            WorkInfo.State.SUCCEEDED -> "succeeded"
            WorkInfo.State.FAILED, WorkInfo.State.CANCELLED -> "failed"
        }
        val http = data.getInt(BackgroundUploadWorker.KEY_HTTP, -1)
        return JSObject()
            .put("id", info.id.toString())
            .put("state", state)
            .put("bytesSent", data.getLong(BackgroundUploadWorker.KEY_SENT, 0))
            .put("totalBytes", data.getLong(BackgroundUploadWorker.KEY_TOTAL, fallbackTotal).takeIf { it > 0 } ?: fallbackTotal)
            .put("httpStatus", if (http >= 0) http else JSONObject.NULL)
            .put("error", data.getString(BackgroundUploadWorker.KEY_ERROR) ?: JSONObject.NULL)
    }
}
