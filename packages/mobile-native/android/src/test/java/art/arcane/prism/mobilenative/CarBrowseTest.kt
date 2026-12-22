package art.arcane.prism.mobilenative

import androidx.media3.common.Player
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.net.InetAddress
import java.net.ServerSocket
import java.net.URLDecoder
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/** The Android Auto browse client and queue logic against a stand-in worker on 127.0.0.1. */
class CarBrowseTest {
    private lateinit var server: ServerSocket
    private lateinit var base: String
    private val requests = CopyOnWriteArrayList<Pair<String, String?>>()
    private var status = 200

    private val album = "0193a000-0000-7000-8000-00000000a1b0"
    private val t1 = "0193a000-0000-7000-8000-0000000000t1".replace("t", "a")
    private val t2 = "0193a000-0000-7000-8000-0000000000t2".replace("t", "b")
    private val t3 = "0193a000-0000-7000-8000-0000000000t3".replace("t", "c")

    private fun pageFor(node: String, deviceId: String?): String = when (node) {
        "root" -> page(
            "root", "Prism",
            folder("recent", "Recent"), folder("playlists", "Playlists"), folder("albums", "Albums"),
            folder("audiobooks", "Audiobooks"), folder("podcasts", "Podcasts"), folder("downloads", "Downloads"),
        )
        "albums" -> page("albums", "Albums", folder("album:$album", "Apogee", "Solar Winds", "/api/v1/artifacts/art-1"))
        "album:$album" -> page(
            "album:$album", "Apogee",
            playable(t1, "Orbit A", "track", 180_000, null),
            playable(t2, "Orbit B", "track", 200_000, 60_000),
            playable(t3, "Orbit C", "track", 210_000, null),
        )
        "podcast:Daily Prism: Live" -> page("podcast:Daily Prism: Live", "Daily Prism: Live", playable(t1, "Daily 2", "podcast_episode", 900_000, null))
        "downloads" -> page("downloads", "Downloads", *(if (deviceId == "car-phone") arrayOf(playable(t3, "Orbit C", "track", 210_000, null)) else emptyArray()))
        else -> throw IllegalArgumentException(node)
    }

    /** A one-request-per-connection HTTP/1.1 stand-in for the worker's car route. */
    @Before
    fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val sock = runCatching { server.accept() }.getOrNull() ?: break
                sock.use { socket ->
                    val reader = socket.getInputStream().bufferedReader()
                    val target = reader.readLine()?.split(" ")?.getOrNull(1).orEmpty()
                    var auth: String? = null
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                        val (k, v) = line.split(":", limit = 2).let { it[0].trim() to it.getOrElse(1) { "" }.trim() }
                        if (k.equals("Authorization", ignoreCase = true)) auth = v
                    }
                    val query = target.substringAfter('?', "").split("&").filter { it.isNotEmpty() }.associate {
                        val (k, v) = it.split("=", limit = 2)
                        k to URLDecoder.decode(v, "UTF-8")
                    }
                    val node = query["node"] ?: "root"
                    requests += node to query["device_id"]
                    val (code, body) = when {
                        !target.startsWith("/api/v1/car/browse") -> 404 to "{}"
                        auth != "Bearer tok-1" -> 401 to """{"code":"unauthorized","message":"no"}"""
                        status != 200 -> status to """{"code":"x","message":"Prism is restarting"}"""
                        else -> runCatching { 200 to pageFor(node, query["device_id"]) }
                            .getOrElse { 404 to """{"code":"not_found","message":"no car node"}""" }
                    }
                    val bytes = body.toByteArray()
                    val head = "HTTP/1.1 $code X\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
                    socket.getOutputStream().apply {
                        write(head.toByteArray())
                        write(bytes)
                        flush()
                    }
                }
            }
        }
        base = "http://127.0.0.1:${server.localPort}"
    }

    @After
    fun stop() = server.close()

    private fun client(token: String = "tok-1", device: String? = "car-phone") =
        CarBrowseClient({ CarSession("$base/", token, device) })

    @Test
    fun aLateBrowseCannotRepopulateTheLibraryAfterSignOut() {
        lateinit var library: CarLibrary
        library = CarLibrary(CarBrowseClient({
            library.clear()
            CarSession(base, "tok-1", "phone")
        }))
        try {
            library.children("album:$album")
            fail("returned stale album")
        } catch (_: CarBrowseException.NotSignedIn) {}
        assertNull(library.node(t1))
        assertTrue(library.queueFor(t2).first.isEmpty())
    }

    @Test
    fun rootListsTheSixBranchesInOrder() {
        val root = client().browse(CarBrowseClient.ROOT)
        assertEquals("Prism", root.title)
        assertEquals(listOf("recent", "playlists", "albums", "audiobooks", "podcasts", "downloads"), root.children.map { it.id })
        assertTrue(root.children.all { it.browsable && !it.playable })
    }

    @Test
    fun foldersAndLeavesParseWithTokenScopedArtwork() {
        val albums = client().browse("albums")
        val apogee = albums.children.single()
        assertEquals("album:$album", apogee.id)
        assertEquals("$base/api/v1/artifacts/art-1?token=tok-1", apogee.artworkUrl)
        assertEquals(CarMediaKind.ALBUM, CarMediaKind.of(apogee))

        val tracks = client().browse(apogee.id).children
        assertEquals(listOf("Orbit A", "Orbit B", "Orbit C"), tracks.map { it.title })
        val b = tracks[1]
        assertTrue(b.playable && !b.browsable)
        assertEquals(t2, b.itemId)
        assertEquals(60_000L, b.progressMs)
        assertNull(tracks[0].progressMs)
        assertNull(tracks[0].artworkUrl)
        assertEquals(CarMediaKind.TRACK, CarMediaKind.of(b))
    }

    @Test
    fun nodeIdsWithColonsAndSpacesSurviveTheQueryString() {
        val eps = client().browse("podcast:Daily Prism: Live")
        assertEquals("Daily Prism: Live", eps.title)
        assertEquals(CarMediaKind.EPISODE, CarMediaKind.of(eps.children.single()))
        assertEquals("podcast:Daily Prism: Live" to null, requests.last())
    }

    @Test
    fun downloadsSendTheOfflineDeviceIdAndOnlyThere() {
        assertEquals(listOf("Orbit C"), client().browse("downloads").children.map { it.title })
        assertEquals("downloads" to "car-phone", requests.last())
        client().browse("albums")
        assertEquals("albums" to null, requests.last())
        assertTrue(client(device = null).browse("downloads").children.isEmpty())
    }

    @Test
    fun signedOutAndServerErrorsAreTyped() {
        try {
            CarBrowseClient({ null }).browse("root")
            fail("expected NotSignedIn")
        } catch (_: CarBrowseException.NotSignedIn) {
        }
        assertTrue(requests.isEmpty())
        try {
            client(token = "stale").browse("root")
            fail("expected NotSignedIn on 401")
        } catch (_: CarBrowseException.NotSignedIn) {
        }
        status = 503
        try {
            client().browse("root")
            fail("expected Http")
        } catch (e: CarBrowseException.Http) {
            assertEquals(503, e.status)
            assertEquals("Prism is restarting", e.message)
        }
    }

    @Test
    fun pickingATrackQueuesItsAlbumFromThatTrack() {
        val lib = CarLibrary(client())
        lib.children(CarBrowseClient.ROOT)
        lib.children("albums")
        lib.children("album:$album")
        val (queue, index) = lib.queueFor(t2)
        assertEquals(listOf("Orbit A", "Orbit B", "Orbit C"), queue.map { it.title })
        assertEquals(1, index)
        assertEquals("Apogee", lib.title("album:$album"))
        // An id the car never browsed has no queue.
        assertEquals(emptyList<CarNode>() to 0, lib.queueFor("missing"))
        // Folders are never queued.
        assertEquals(emptyList<CarNode>() to 0, lib.queueFor("album:$album").let { (q, i) -> q to i })
    }

    @Test
    fun playItemsPayloadResumesTheStartItemAndCarriesKinds() {
        val lib = CarLibrary(client())
        val tracks = lib.children("album:$album")
        val delivered = mutableListOf<JSONObject>()
        CarBridge.playListener = CarBridge.PlayListener { delivered += it }
        try {
            assertTrue(CarBridge.play(tracks, 1, null))
        } finally {
            CarBridge.playListener = null
        }
        val p = delivered.single()
        assertEquals("playItems", p.getString("action"))
        assertEquals(1, p.getInt("startIndex"))
        val items = p.getJSONArray("items")
        assertEquals(3, items.length())
        assertEquals(t2, items.getJSONObject(1).getString("id"))
        assertEquals("track", items.getJSONObject(1).getString("itemKind"))
        assertEquals(60_000L, items.getJSONObject(1).getLong("startPositionMs"))
        assertFalse(items.getJSONObject(0).has("startPositionMs"))
        // A position from the car wins over saved progress.
        val explicit = CarBridge.playItemsPayload(tracks, 1, 5_000)
        assertEquals(5_000L, explicit.getJSONArray("items").getJSONObject(1).getLong("startPositionMs"))
        val queue = tracks + listOf("audiobook", "podcast_episode").map { tracks[1].copy(itemKind = it) }
        val following = CarBridge.playItemsPayload(queue, 0, null).getJSONArray("items")
        assertFalse(following.getJSONObject(1).has("startPositionMs"))
        assertEquals(60_000L, following.getJSONObject(3).getLong("startPositionMs"))
        assertEquals(60_000L, following.getJSONObject(4).getLong("startPositionMs"))
        // With the app's web layer gone there's nobody to play it.
        assertFalse(CarBridge.play(tracks, 0, null))
    }

    @Test
    fun headUnitSeekButtonsMapToRemoteCommands() {
        assertEquals(CarTransport.Action("next", null, null), CarTransport.seekAction(Player.COMMAND_SEEK_TO_NEXT, 0))
        assertEquals(CarTransport.Action("previous", null, null), CarTransport.seekAction(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM, 0))
        assertEquals(CarTransport.Action("skipBackward", 15, null), CarTransport.seekAction(Player.COMMAND_SEEK_BACK, 0))
        assertEquals(CarTransport.Action("skipForward", 30, null), CarTransport.seekAction(Player.COMMAND_SEEK_FORWARD, 0))
        assertEquals(CarTransport.Action("seek", null, 42_000), CarTransport.seekAction(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, 42_000))
        assertEquals(CarMediaKind.AUDIOBOOKS, CarMediaKind.of(CarNode("audiobooks", "Audiobooks", null, null, true, false, null, null, null, null)))
    }

    private fun page(node: String, title: String, vararg children: JSONObject): String =
        JSONObject().put("node", node).put("title", title).put("children", org.json.JSONArray(children.toList())).toString()

    private fun folder(id: String, title: String, subtitle: String? = null, art: String? = null): JSONObject =
        JSONObject().put("id", id).put("title", title).put("subtitle", subtitle ?: JSONObject.NULL)
            .put("artwork_url", art ?: JSONObject.NULL).put("browsable", true).put("playable", false)
            .put("item_id", JSONObject.NULL).put("item_kind", JSONObject.NULL)
            .put("duration_ms", JSONObject.NULL).put("progress_ms", JSONObject.NULL)

    private fun playable(id: String, title: String, kind: String, duration: Long, progress: Long?): JSONObject =
        JSONObject().put("id", id).put("title", title).put("subtitle", "Solar Winds").put("artwork_url", JSONObject.NULL)
            .put("browsable", false).put("playable", true).put("item_id", id).put("item_kind", kind)
            .put("duration_ms", duration).put("progress_ms", progress ?: JSONObject.NULL)
}
