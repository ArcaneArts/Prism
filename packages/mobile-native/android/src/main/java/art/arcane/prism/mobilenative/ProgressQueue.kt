package art.arcane.prism.mobilenative

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.time.Instant
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit

/**
 * A progress write the car couldn't deliver (no signal, the worker down, the session refreshing),
 * kept with the time it was made on the phone and sent again later. The worker keeps a write only
 * when it's newer than what it holds, so a late replay never rewinds a position another device
 * moved on. [owner] is the car link's `baseUrl|userId|profile`: a flush sends only the current
 * owner's writes, so relinking to another profile never files one profile's progress under another.
 */
data class PendingProgress(
    val owner: String,
    val itemId: String,
    val positionMs: Long,
    val percentComplete: Double,
    val playbackRate: Double,
    val completed: Boolean,
    /** Milliseconds since the epoch, on the phone's clock. */
    val recordedAtMs: Long,
) {
    /** The body of `PUT /api/v1/progress/{item}`. */
    fun body(): JSONObject = JSONObject()
        .put("position_ms", positionMs.coerceAtLeast(0))
        .put("percent_complete", percentComplete)
        .put("playback_rate", playbackRate)
        .put("completed", completed)
        .put("client_updated_at", timestamp(recordedAtMs))

    fun toJson(): JSONObject = JSONObject()
        .put("owner", owner)
        .put("itemId", itemId)
        .put("positionMs", positionMs)
        .put("percentComplete", percentComplete)
        .put("playbackRate", playbackRate)
        .put("completed", completed)
        .put("recordedAtMs", recordedAtMs)

    companion object {
        /** RFC 3339 in UTC with milliseconds, e.g. `2027-01-15T08:00:05.000Z`. */
        fun timestamp(ms: Long): String =
            DateTimeFormatter.ISO_INSTANT.format(Instant.ofEpochMilli(ms).truncatedTo(ChronoUnit.MILLIS)).let {
                // ISO_INSTANT drops a zero fraction; keep three digits so every stamp reads alike.
                if (it.contains('.')) it else it.removeSuffix("Z") + ".000Z"
            }

        fun fromJson(o: JSONObject): PendingProgress? = runCatching {
            PendingProgress(
                owner = o.getString("owner"),
                itemId = o.getString("itemId"),
                positionMs = o.getLong("positionMs"),
                percentComplete = o.getDouble("percentComplete"),
                playbackRate = o.getDouble("playbackRate"),
                completed = o.getBoolean("completed"),
                recordedAtMs = o.getLong("recordedAtMs"),
            )
        }.getOrNull()
    }
}

/** Where queued writes live: a file in the app, memory in tests. */
interface PendingProgressStore {
    fun load(): List<PendingProgress>
    fun save(entries: List<PendingProgress>)
}

class FilePendingProgressStore(private val file: File) : PendingProgressStore {
    @Synchronized
    override fun load(): List<PendingProgress> = runCatching {
        if (!file.exists()) return emptyList()
        val arr = JSONArray(file.readText())
        (0 until arr.length()).mapNotNull { PendingProgress.fromJson(arr.getJSONObject(it)) }
    }.getOrDefault(emptyList())

    @Synchronized
    override fun save(entries: List<PendingProgress>) {
        if (entries.isEmpty()) {
            file.delete()
            return
        }
        file.parentFile?.mkdirs()
        val tmp = File(file.parentFile, file.name + ".tmp")
        tmp.writeText(JSONArray(entries.map { it.toJson() }).toString())
        if (!tmp.renameTo(file)) {
            file.writeText(tmp.readText())
            tmp.delete()
        }
    }
}

class MemoryPendingProgressStore(initial: List<PendingProgress> = emptyList()) : PendingProgressStore {
    private var entries = initial

    @Synchronized
    override fun load(): List<PendingProgress> = entries

    @Synchronized
    override fun save(entries: List<PendingProgress>) {
        this.entries = entries
    }
}

data class ProgressFlush(val sent: Int = 0, val dropped: Int = 0, val kept: Int = 0)

/** Keeps only the newest write per item (an older one would be ignored by the worker anyway). */
class ProgressQueue(private val store: PendingProgressStore) {
    private val flushLock = Any()

    /** Queued writes, oldest first. */
    @Synchronized
    fun pending(owner: String? = null): List<PendingProgress> =
        store.load().filter { owner == null || it.owner == owner }.sortedBy { it.recordedAtMs }

    @Synchronized
    fun enqueue(entry: PendingProgress) {
        val all = store.load()
        val existing = all.firstOrNull { it.owner == entry.owner && it.itemId == entry.itemId }
        if (existing != null && existing.recordedAtMs > entry.recordedAtMs) return
        store.save(all.filter { it !== existing } + entry)
    }

    /** Forgets queued writes for the item that [entry] (just delivered) supersedes. */
    @Synchronized
    fun removeSupersededBy(entry: PendingProgress) {
        store.save(store.load().filterNot { it.owner == entry.owner && it.itemId == entry.itemId && it.recordedAtMs <= entry.recordedAtMs })
    }

    /** Sends [owner]'s writes oldest first, stopping while the worker is unreachable; one flush at a time. */
    fun flush(owner: String, send: (PendingProgress) -> Unit): ProgressFlush = synchronized(flushLock) {
        val mine = pending(owner)
        var sent = 0
        var dropped = 0
        for ((i, entry) in mine.withIndex()) {
            try {
                send(entry)
                sent++
            } catch (e: Exception) {
                if (isRetryable(e)) return ProgressFlush(sent, dropped, mine.size - i)
                dropped++
            }
            removeSupersededBy(entry)
        }
        ProgressFlush(sent, dropped, 0)
    }

    companion object {
        /**
         * Worth trying again: no answer (offline, timed out), signed out for now (the session is
         * refreshing), or the worker busy or broken. A refusal (the item is gone or no longer
         * allowed) won't get better.
         */
        fun isRetryable(e: Throwable): Boolean = when (e) {
            is IOException -> true
            is CarBrowseException.NotSignedIn -> true
            is CarBrowseException.Http -> e.status == 408 || e.status == 429 || e.status >= 500
            else -> false
        }
    }
}
