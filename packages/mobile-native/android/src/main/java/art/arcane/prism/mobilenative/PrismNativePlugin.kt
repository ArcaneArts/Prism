package art.arcane.prism.mobilenative

import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/** Capacitor bridge for Prism Mobile (Android). JS name: `PrismNative`. */
@CapacitorPlugin(name = "PrismNative")
class PrismNativePlugin : Plugin() {
    private lateinit var vault: OfflineVault
    private lateinit var loopback: LoopbackDecryptServer
    private lateinit var keystore: KeystoreManager
    private val io: ExecutorService = Executors.newCachedThreadPool { r -> Thread(r, "prism-native-io").apply { isDaemon = true } }

    private lateinit var profilePins: ProfilePins

    override fun load() {
        profilePins = ProfilePins(activity, io)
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
        UploadJobs.listeners += uploadListener
        io.execute { UploadJobs.outbox(context).sweep() }
    }

    override fun handleOnDestroy() {
        profilePins.cancel()
        BackgroundAudioService.commandListener = null
        CarBridge.playListener = null
        UploadJobs.listeners -= uploadListener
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

    @PluginMethod
    fun unregisterEncryptedStream(call: PluginCall) {
        val url = call.getString("url") ?: return call.reject("A stream URL is required", "INVALID_ARGUMENT")
        loopback.unregister(url)
        call.resolve()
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
        val removed = OfflineSyncRunner.forget(context)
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
            OfflineSyncRunner.configure(context, settings, handed)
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
            .put("held", JSONArray(OfflineSyncRunner.manifest(context).list().filter(vault::contains).map {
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

    @PluginMethod
    fun profilePinStatus(call: PluginCall) {
        profilePins.status(call, call.getString("key") ?: return call.reject("Missing profile."))
    }

    @PluginMethod
    fun saveProfilePin(call: PluginCall) {
        val key = call.getString("key") ?: return call.reject("Missing profile.")
        val pin = call.getString("pin")?.takeIf { it.isNotEmpty() } ?: return call.reject("Missing PIN.")
        profilePins.authenticate(call, key, pin)
    }

    @PluginMethod
    fun readProfilePin(call: PluginCall) {
        profilePins.authenticate(call, call.getString("key") ?: return call.reject("Missing profile."), null)
    }

    @PluginMethod
    fun forgetProfilePin(call: PluginCall) {
        profilePins.forget(call, call.getString("key") ?: return call.reject("Missing profile."))
    }

    @PluginMethod
    fun clearProfilePins(call: PluginCall) = profilePins.forget(call, null)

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
            skipByTime = call.getBoolean("spokenWord", false) == true || call.getBoolean("video", false) == true,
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

    private val uploadListener: UploadListener = { upload, waiting -> notifyListeners("uploadChanged", json(upload, waiting)) }

    /** Returns the address the page sends the file to. Once it is here, the app uploads it. */
    @PluginMethod
    fun prepareUpload(call: PluginCall) = background(call, "UPLOAD_PREPARE") {
        val sealing = call.getObject("sealing", null)?.let {
            OutgoingUpload.Sealing(it.getString("key")!!, it.getString("salt")!!, it.getInt("chunkSize"))
        }
        val upload = OutgoingUpload(
            uploadId = requireNotNull(call.getString("uploadId")) { "uploadId is required" },
            baseUrl = requireNotNull(call.getString("baseUrl")) { "baseUrl is required" },
            linkKey = requireNotNull(call.getString("linkKey")) { "linkKey is required" },
            name = requireNotNull(call.getString("name")) { "name is required" },
            size = call.data.getLong("sizeBytes"),
            partBytes = call.data.getLong("partBytes"),
            directS3 = call.getBoolean("directS3") ?: false,
            sealing = sealing,
        )
        loopback.start()
        val outbox = UploadJobs.outbox(context)
        val url = loopback.receive(outbox.incoming(upload), upload.size) {
            outbox.add(upload)
            UploadJobs.wake(context)
        }
        call.resolve(JSObject().put("url", url))
    }

    @PluginMethod
    fun listUploads(call: PluginCall) = background(call, "UPLOAD_LIST") {
        call.resolve(JSObject().put("uploads", JSONArray(UploadJobs.outbox(context).list().map { json(it, waiting = false) })))
    }

    @PluginMethod
    fun retryUpload(call: PluginCall) = background(call, "UPLOAD_RETRY") {
        UploadJobs.outbox(context).retry(requireNotNull(call.getString("uploadId")) { "uploadId is required" })
        UploadJobs.wake(context)
        call.resolve()
    }

    /** Forgets an upload and its file. The page cancels it with the worker. */
    @PluginMethod
    fun removeUpload(call: PluginCall) = background(call, "UPLOAD_REMOVE") {
        UploadJobs.outbox(context).remove(requireNotNull(call.getString("uploadId")) { "uploadId is required" })
        call.resolve()
    }

    @PluginMethod
    fun clearUploads(call: PluginCall) = background(call, "UPLOAD_CLEAR") {
        UploadJobs.outbox(context).wipe()
        call.resolve()
    }

    private fun json(upload: OutgoingUpload, waiting: Boolean): JSObject = JSObject()
        .put("uploadId", upload.uploadId)
        .put("linkKey", upload.linkKey)
        .put("name", upload.name)
        .put("sizeBytes", upload.size)
        .put("sentBytes", upload.sent)
        .put("totalBytes", upload.total)
        .put("finished", upload.finished)
        .put("refusal", upload.refusal ?: JSONObject.NULL)
        .put("waiting", waiting)
}
