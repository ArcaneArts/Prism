package art.arcane.prism.mobilenative

import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * Car playback with the app closed: the car's own worker session, playback sessions turned into
 * URLs ExoPlayer can open, and progress reports. Plain Kotlin with no Android types, so the JVM
 * unit tests run it against a real HTTP server.
 */

/** The car's companion session (`POST /api/v1/auth/companion`), as kept on disk. */
data class CarCredentials(
    val baseUrl: String,
    val refreshToken: String,
    val deviceId: String?,
    /** `baseUrl|userId|profile`: tells the web layer whether this still matches who's signed in. */
    val linkKey: String,
) {
    fun toJson(): String = JSONObject()
        .put("baseUrl", baseUrl)
        .put("refreshToken", refreshToken)
        .put("deviceId", deviceId ?: JSONObject.NULL)
        .put("linkKey", linkKey)
        .toString()

    companion object {
        fun fromJson(json: String): CarCredentials? = runCatching {
            val o = JSONObject(json)
            CarCredentials(
                baseUrl = o.getString("baseUrl"),
                refreshToken = o.getString("refreshToken"),
                deviceId = if (o.isNull("deviceId")) null else o.optString("deviceId").takeIf { it.isNotEmpty() },
                linkKey = o.getString("linkKey"),
            )
        }.getOrNull()
    }
}

/** Where the credentials live: the Keystore-backed store in the app, memory in tests. */
interface CarCredentialStore {
    fun load(): CarCredentials?
    fun save(credentials: CarCredentials?)
}

/**
 * Hands out a fresh access token for the car's session. Refresh tokens rotate (and a replayed one
 * signs the whole session out), so each rotation is saved before the new token is used.
 */
class CarAuth(
    private val store: CarCredentialStore,
    private val clock: () -> Long = System::currentTimeMillis,
    private val timeoutMs: Int = 10_000,
) {
    private var accessToken: String? = null
    private var expiresAtMs = 0L

    @Synchronized
    fun linkKey(): String? = store.load()?.linkKey

    /** Takes over a session the web layer just minted. The previous one, if any, is signed out. */
    @Synchronized
    fun link(credentials: CarCredentials, accessToken: String, expiresInSecs: Long) {
        val previous = currentSessionOrNull()
        store.save(credentials)
        this.accessToken = accessToken
        expiresAtMs = clock() + expiresInSecs * 1000
        previous?.let { signOutQuietly(it) }
    }

    /** The session to call the worker with, refreshed when needed; null when nobody linked one. */
    @Synchronized
    fun session(): CarSession? {
        val creds = store.load() ?: return null
        val token = accessToken
        if (token != null && clock() < expiresAtMs - REFRESH_MARGIN_MS) {
            return CarSession(creds.baseUrl, token, creds.deviceId)
        }
        val conn = URL(creds.baseUrl.trimEnd('/') + "/api/v1/auth/refresh").openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.requestMethod = "POST"
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json")
            conn.outputStream.use { it.write(JSONObject().put("refresh_token", creds.refreshToken).toString().toByteArray()) }
            val status = conn.responseCode
            if (status == 401 || status == 403) {
                // Signed out elsewhere (or the token was replayed): forget it.
                store.save(null)
                accessToken = null
                return null
            }
            if (status !in 200..299) throw IOException("Prism answered $status while refreshing the car session")
            val body = JSONObject(conn.inputStream.bufferedReader().use { it.readText() })
            store.save(creds.copy(refreshToken = body.getString("refresh_token")))
            accessToken = body.getString("access_token")
            expiresAtMs = clock() + body.optLong("expires_in_secs", 900) * 1000
            return CarSession(creds.baseUrl, accessToken!!, creds.deviceId)
        } finally {
            conn.disconnect()
        }
    }

    /** Signs the car's session out on the worker (best effort) and forgets it. */
    @Synchronized
    fun signOut() {
        val current = currentSessionOrNull()
        store.save(null)
        accessToken = null
        current?.let { signOutQuietly(it) }
    }

    private fun currentSessionOrNull(): CarSession? = runCatching { session() }.getOrNull()

    private fun signOutQuietly(session: CarSession) {
        runCatching {
            val conn = URL(session.baseUrl.trimEnd('/') + "/api/v1/auth/logout").openConnection() as HttpURLConnection
            try {
                conn.connectTimeout = timeoutMs
                conn.readTimeout = timeoutMs
                conn.requestMethod = "POST"
                conn.setRequestProperty("Authorization", "Bearer ${session.accessToken}")
                conn.responseCode
            } finally {
                conn.disconnect()
            }
        }
    }

    private companion object {
        const val REFRESH_MARGIN_MS = 60_000L
    }
}

class CarPlaybackException(message: String) : Exception(message)

/** What to hand ExoPlayer for one item. */
data class CarSource(val url: String, val durationMs: Long?, val mediaFileId: String, val delivery: String)

/** Registers byte sources with the loopback server; an interface so tests can stand in. */
interface CarLoopback {
    fun registerEncrypted(presignedUrl: String, params: DecryptionParams): String
    fun registerReader(reader: PlaintextRangeReader, size: Long, contentType: String): String
}

/**
 * Opens playback sessions as the car and reports progress, like the web player does. Encrypted S3
 * goes through the loopback decryptor; worker streams go through it too, so each range request
 * carries a fresh token (an access token outlives neither an audiobook nor a long drive).
 */
class CarPlaybackClient(
    private val session: () -> CarSession?,
    private val loopback: CarLoopback,
    private val timeoutMs: Int = 15_000,
    /** Who's linked (`baseUrl|userId|profile`), known even with no signal; null when nobody is. */
    private val owner: (() -> String?)? = null,
    /** With [owner], progress that can't reach the worker is kept and sent on the next report or [replayProgress]. */
    private val progressQueue: ProgressQueue? = null,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    fun open(itemId: String, startPositionMs: Long?): CarSource {
        val s = session() ?: throw CarBrowseException.NotSignedIn()
        val req = JSONObject()
            .put("item_id", itemId)
            .put("media_file_id", JSONObject.NULL)
            .put("start_position_ms", startPositionMs ?: JSONObject.NULL)
            .put("audio_stream_index", JSONObject.NULL)
            .put("subtitle_stream_index", JSONObject.NULL)
            .put("capabilities", CAPABILITIES)
        val res = call(s, "POST", "/api/v1/playback/session", req)
        val delivery = res.getString("delivery")
        val streamUrl = res.getString("stream_url")
        val duration = if (res.isNull("duration_ms")) null else res.optLong("duration_ms")
        val fileId = res.getString("media_file_id")
        val url = when (delivery) {
            "s3_direct" -> {
                val dec = res.optJSONObject("decryption")
                if (dec == null) streamUrl else loopback.registerEncrypted(streamUrl, DecryptionParams.fromMap(dec.toMap()))
            }
            "worker_stream" -> {
                val abs = absolute(s.baseUrl, streamUrl)
                val reader = WorkerStreamReader(abs, session, timeoutMs)
                loopback.registerReader(reader, reader.size(), "application/octet-stream")
            }
            else -> throw CarPlaybackException("This file needs a transcode, which car playback doesn't do yet.")
        }
        return CarSource(url, duration, fileId, delivery)
    }

    /**
     * `PUT /api/v1/progress/{item}`: keeps Continue Listening in step with the car. Each write
     * carries the time it was made here; one that can't get through (no signal on the road) is
     * queued and goes out, oldest first, ahead of the next one that can.
     */
    fun reportProgress(
        itemId: String,
        positionMs: Long,
        durationMs: Long?,
        playbackRate: Float,
        completed: Boolean,
        recordedAtMs: Long = clock(),
    ) {
        val percent = if (durationMs != null && durationMs > 0) (positionMs.toDouble() / durationMs).coerceIn(0.0, 1.0) else 0.0
        val entry = PendingProgress(
            owner = owner?.invoke().orEmpty(),
            itemId = itemId,
            positionMs = positionMs,
            percentComplete = if (completed) 1.0 else percent,
            playbackRate = playbackRate.toDouble(),
            completed = completed,
            recordedAtMs = recordedAtMs,
        )
        try {
            session() ?: return
            replayProgress()
            send(entry)
            progressQueue?.removeSupersededBy(entry)
        } catch (e: Exception) {
            val queue = progressQueue
            if (queue == null || entry.owner.isEmpty() || !ProgressQueue.isRetryable(e)) throw e
            queue.enqueue(entry)
        }
    }

    /** Sends progress queued while the worker was out of reach; null with nothing to send. */
    fun replayProgress(): ProgressFlush? {
        val queue = progressQueue ?: return null
        val who = owner?.invoke() ?: return null
        if (queue.pending(who).isEmpty()) return null
        return queue.flush(who) { send(it) }
    }

    private fun send(entry: PendingProgress) {
        val s = session() ?: throw CarBrowseException.NotSignedIn()
        call(s, "PUT", "/api/v1/progress/${entry.itemId}", entry.body())
    }

    private fun call(s: CarSession, method: String, path: String, body: JSONObject): JSONObject {
        val conn = URL(s.baseUrl.trimEnd('/') + path).openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.requestMethod = method
            conn.doOutput = true
            conn.setRequestProperty("Authorization", "Bearer ${s.accessToken}")
            conn.setRequestProperty("Content-Type", "application/json")
            conn.setRequestProperty("Accept", "application/json")
            conn.outputStream.use { it.write(body.toString().toByteArray()) }
            val status = conn.responseCode
            if (status == 401) throw CarBrowseException.NotSignedIn()
            val text = (if (status in 200..299) conn.inputStream else conn.errorStream)?.bufferedReader()?.use { it.readText() }.orEmpty()
            if (status !in 200..299) {
                val message = runCatching { JSONObject(text).optString("message") }.getOrNull()
                throw CarBrowseException.Http(status, message?.takeIf { it.isNotEmpty() } ?: "Prism answered $status")
            }
            return if (text.isBlank()) JSONObject() else JSONObject(text)
        } finally {
            conn.disconnect()
        }
    }

    companion object {
        /** What ExoPlayer plays as it is, so the worker transcodes only what it truly can't. */
        val CAPABILITIES: JSONObject
            get() = JSONObject()
                .put("video_codecs", JSONArray())
                .put("audio_codecs", JSONArray(listOf("mp3", "aac", "alac", "flac", "opus", "vorbis", "pcm", "ac3", "eac3")))
                .put("containers", JSONArray(listOf("mp3", "mp4", "m4a", "m4b", "flac", "ogg", "opus", "wav", "webm", "matroska", "aac")))
                .put("supports_s3_direct_decrypt", true)
                .put("max_bitrate_bps", JSONObject.NULL)

        fun absolute(baseUrl: String, path: String): String =
            if (path.startsWith("http://") || path.startsWith("https://")) path else baseUrl.trimEnd('/') + path

        private fun JSONObject.toMap(): Map<String, Any?> = keys().asSequence().associateWith { if (isNull(it)) null else get(it) }
    }
}

/** Ranges of a worker stream, each fetched with whatever token is current. */
class WorkerStreamReader(
    private val url: String,
    private val session: () -> CarSession?,
    private val timeoutMs: Int = 15_000,
) : PlaintextRangeReader {
    /** The stream's length, from the `Content-Range` of a one-byte request. */
    fun size(): Long {
        val conn = open("bytes=0-0")
        try {
            val status = conn.responseCode
            if (status == 401) throw CarBrowseException.NotSignedIn()
            conn.inputStream.use { it.readBytes() }
            val total = conn.getHeaderField("Content-Range")?.substringAfterLast('/')?.toLongOrNull()
            return when {
                status == 206 && total != null -> total
                status == 200 -> conn.contentLengthLong.takeIf { it >= 0 } ?: throw IOException("the stream has no length")
                else -> throw IOException("Prism answered $status for the stream")
            }
        } finally {
            conn.disconnect()
        }
    }

    override fun read(start: Long, endExclusive: Long): ByteArray {
        if (endExclusive <= start) return ByteArray(0)
        val conn = open("bytes=$start-${endExclusive - 1}")
        try {
            val status = conn.responseCode
            if (status == 401) throw CarBrowseException.NotSignedIn()
            if (status != 206) throw IOException("Prism answered $status for a stream range")
            return conn.inputStream.use { it.readBytes() }
        } finally {
            conn.disconnect()
        }
    }

    private fun open(range: String): HttpURLConnection {
        val s = session() ?: throw CarBrowseException.NotSignedIn()
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = timeoutMs
        conn.readTimeout = timeoutMs
        conn.useCaches = false
        conn.setRequestProperty("Authorization", "Bearer ${s.accessToken}")
        conn.setRequestProperty("Range", range)
        return conn
    }
}

/**
 * When to tell the worker where the car is: every [intervalMs] while playing, and at once on
 * pause, skip, seek or the end. Pure, so the timing is testable without a player.
 */
class CarProgressClock(private val intervalMs: Long = 10_000) {
    private var lastReportAt = Long.MIN_VALUE

    fun shouldReport(nowMs: Long, playing: Boolean, force: Boolean): Boolean {
        if (force || (playing && (lastReportAt == Long.MIN_VALUE || nowMs - lastReportAt >= intervalMs))) {
            lastReportAt = nowMs
            return true
        }
        return false
    }
}
