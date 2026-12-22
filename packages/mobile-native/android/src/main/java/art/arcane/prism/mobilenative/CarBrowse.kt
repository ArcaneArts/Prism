package art.arcane.prism.mobilenative

import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

/**
 * The worker's car tree (`GET /api/v1/car/browse?node=`) for Android Auto. Plain Kotlin with no
 * Android types, so the JVM unit tests run it against a real HTTP server.
 */

/** Who the head unit browses as: the signed-in app's worker, token and offline device id. */
data class CarSession(val baseUrl: String, val accessToken: String, val deviceId: String?, val linkKey: String? = null)

data class CarNode(
    /** Pass back as `node` for a folder; the item id for something playable. */
    val id: String,
    val title: String,
    val subtitle: String?,
    /** Absolute, token-scoped, or null. */
    val artworkUrl: String?,
    val browsable: Boolean,
    val playable: Boolean,
    val itemId: String?,
    val itemKind: String?,
    val durationMs: Long?,
    val progressMs: Long?,
) {
    val queuedStartMs: Long?
        get() = progressMs?.takeIf { itemKind == "audiobook" || itemKind == "podcast_episode" }
}

data class CarPage(val node: String, val title: String, val children: List<CarNode>)

sealed class CarBrowseException(message: String) : Exception(message) {
    class NotSignedIn : CarBrowseException("Open Prism on your phone and sign in.")
    class Http(val status: Int, detail: String) : CarBrowseException(detail)
}

class CarBrowseClient(
    private val session: () -> CarSession?,
    private val timeoutMs: Int = 10_000,
) {
    fun browse(node: String): CarPage {
        val s = session() ?: throw CarBrowseException.NotSignedIn()
        val base = s.baseUrl.trimEnd('/')
        val query = buildString {
            append("node=").append(URLEncoder.encode(node, "UTF-8"))
            if (node == DOWNLOADS && !s.deviceId.isNullOrEmpty()) {
                append("&device_id=").append(URLEncoder.encode(s.deviceId, "UTF-8"))
            }
        }
        val conn = URL("$base/api/v1/car/browse?$query").openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.instanceFollowRedirects = false
            conn.setRequestProperty("Authorization", "Bearer ${s.accessToken}")
            conn.setRequestProperty("Accept", "application/json")
            val status = conn.responseCode
            if (status == 401) throw CarBrowseException.NotSignedIn()
            if (status !in 200..299) {
                val body = conn.errorStream?.bufferedReader()?.use { it.readText() }.orEmpty()
                val message = runCatching { JSONObject(body).optString("message") }.getOrNull()
                throw CarBrowseException.Http(status, message?.takeIf { it.isNotEmpty() } ?: "Prism answered $status")
            }
            val body = conn.inputStream.bufferedReader().use { it.readText() }
            return parse(body, base, s.accessToken)
        } finally {
            conn.disconnect()
        }
    }

    companion object {
        const val ROOT = "root"
        const val DOWNLOADS = "downloads"

        fun parse(json: String, baseUrl: String, accessToken: String): CarPage {
            val obj = JSONObject(json)
            val arr: JSONArray = obj.getJSONArray("children")
            val children = (0 until arr.length()).map { i ->
                val c = arr.getJSONObject(i)
                CarNode(
                    id = c.getString("id"),
                    title = c.getString("title"),
                    subtitle = c.optStringOrNull("subtitle"),
                    artworkUrl = c.optStringOrNull("artwork_url")?.let { absoluteArtwork(it, baseUrl, accessToken) },
                    browsable = c.optBoolean("browsable"),
                    playable = c.optBoolean("playable"),
                    itemId = c.optStringOrNull("item_id"),
                    itemKind = c.optStringOrNull("item_kind"),
                    durationMs = c.optLongOrNull("duration_ms"),
                    progressMs = c.optLongOrNull("progress_ms"),
                )
            }
            return CarPage(obj.getString("node"), obj.getString("title"), children)
        }

        /** Head units fetch artwork without our headers, so the token rides in the query. */
        fun absoluteArtwork(path: String, baseUrl: String, accessToken: String): String {
            val abs = if (path.startsWith("http://") || path.startsWith("https://")) path else baseUrl.trimEnd('/') + path
            val sep = if ('?' in abs) '&' else '?'
            return "$abs${sep}token=${URLEncoder.encode(accessToken, "UTF-8")}"
        }

        private fun JSONObject.optStringOrNull(key: String): String? =
            if (isNull(key) || !has(key)) null else optString(key).takeIf { it.isNotEmpty() }

        private fun JSONObject.optLongOrNull(key: String): Long? =
            if (isNull(key) || !has(key)) null else optLong(key)
    }
}

/**
 * Pages the head unit has opened, so `onGetItem` and queue building don't refetch. A queue is
 * the playable siblings of the chosen item in the folder it was picked from: pick track 3 of an
 * album and the album plays from track 3.
 */
class CarLibrary(private val client: CarBrowseClient) {
    @Volatile private var generation = 0L
    private val pages = LinkedHashMap<String, CarPage>()
    private val parentOf = HashMap<String, String>()
    private val nodes = HashMap<String, CarNode>()

    fun children(parentId: String): List<CarNode> {
        val requested = generation
        val page = client.browse(parentId)
        synchronized(this) {
            if (requested != generation) throw CarBrowseException.NotSignedIn()
            pages[parentId] = page
            for (child in page.children) {
                nodes[child.id] = child
                parentOf[child.id] = parentId
            }
        }
        return page.children
    }

    @Synchronized
    fun node(id: String): CarNode? = nodes[id]

    @Synchronized
    fun title(id: String): String? = if (id == CarBrowseClient.ROOT) "Prism" else pages[id]?.title ?: nodes[id]?.title

    /** The queue for a chosen item, and where in it to start. */
    @Synchronized
    fun queueFor(itemId: String): Pair<List<CarNode>, Int> {
        val parent = parentOf[itemId]
        val siblings = parent?.let { pages[it] }?.children?.filter { it.playable }.orEmpty()
        val index = siblings.indexOfFirst { it.id == itemId }
        if (index >= 0) return siblings to index
        return listOfNotNull(nodes[itemId]?.takeIf { it.playable }) to 0
    }

    @Synchronized
    fun clear() {
        generation++
        pages.clear()
        parentOf.clear()
        nodes.clear()
    }
}

/**
 * Between the app's web layer and the car service: the web layer pushes the session in, and the
 * service asks it to play a queue. `playItemsPayload` is the `remoteCommand` event the web layer
 * receives (`action: "playItems"`).
 */
object CarBridge {
    fun interface PlayListener {
        fun onPlayItems(payload: JSONObject)
    }

    @Volatile var session: CarSession? = null
    @Volatile var playListener: PlayListener? = null
    @Volatile var onAccountChange: (() -> Unit)? = null

    /** False when the app isn't running to take the queue (it plays in the app's web player). */
    fun play(items: List<CarNode>, startIndex: Int, startPositionMs: Long?): Boolean {
        val listener = playListener ?: return false
        listener.onPlayItems(playItemsPayload(items, startIndex, startPositionMs))
        return true
    }

    fun playItemsPayload(items: List<CarNode>, startIndex: Int, startPositionMs: Long?): JSONObject {
        val start = startIndex.coerceIn(0, maxOf(0, items.size - 1))
        val arr = JSONArray()
        items.forEachIndexed { i, n ->
            val o = JSONObject()
                .put("id", n.itemId ?: n.id)
                .put("title", n.title)
                .put("subtitle", n.subtitle ?: JSONObject.NULL)
                .put("itemKind", n.itemKind ?: "track")
                .put("durationMs", n.durationMs ?: JSONObject.NULL)
            // Resume where this profile left off, unless the car asked for a position.
            val resume = if (i == start) startPositionMs ?: n.progressMs else n.queuedStartMs
            if (resume != null && resume > 0) o.put("startPositionMs", resume)
            arr.put(o)
        }
        return JSONObject().put("action", "playItems").put("items", arr).put("startIndex", start)
    }
}

/** What a node is, for the head unit's icons and layouts. */
enum class CarMediaKind {
    MIXED, ALBUMS, PLAYLISTS, AUDIOBOOKS, PODCASTS, ALBUM, PLAYLIST, PODCAST, TRACK, AUDIOBOOK, EPISODE;

    companion object {
        fun of(node: CarNode): CarMediaKind = when {
            node.playable -> when (node.itemKind) {
                "audiobook" -> AUDIOBOOK
                "podcast_episode" -> EPISODE
                else -> TRACK
            }
            node.id == "albums" -> ALBUMS
            node.id == "playlists" -> PLAYLISTS
            node.id == "audiobooks" -> AUDIOBOOKS
            node.id == "podcasts" -> PODCASTS
            node.id.startsWith("album:") -> ALBUM
            node.id.startsWith("playlist:") -> PLAYLIST
            node.id.startsWith("podcast:") -> PODCAST
            else -> MIXED
        }
    }
}

/** Head-unit seek buttons as the web player's remote commands. */
object CarTransport {
    data class Action(val action: String, val intervalSeconds: Int?, val positionMs: Long?)

    fun seekAction(seekCommand: Int, positionMs: Long): Action = when (seekCommand) {
        androidx.media3.common.Player.COMMAND_SEEK_TO_NEXT,
        androidx.media3.common.Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> Action("next", null, null)
        androidx.media3.common.Player.COMMAND_SEEK_TO_PREVIOUS,
        androidx.media3.common.Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> Action("previous", null, null)
        androidx.media3.common.Player.COMMAND_SEEK_BACK -> Action("skipBackward", 15, null)
        androidx.media3.common.Player.COMMAND_SEEK_FORWARD -> Action("skipForward", 30, null)
        else -> Action("seek", null, positionMs.coerceAtLeast(0))
    }
}
