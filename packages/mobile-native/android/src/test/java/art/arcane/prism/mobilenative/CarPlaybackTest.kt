package art.arcane.prism.mobilenative

import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.URL
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

/**
 * Car playback with the app closed, against a stand-in worker on 127.0.0.1: the car's own session
 * (rotation saved, sign-out on 401, replacing a link), playback sessions turned into loopback URLs
 * (a worker stream read range by range with a fresh token each time), and progress reports.
 */
class CarPlaybackTest {
    private class Req(val method: String, val path: String, val headers: Map<String, String>, val body: String)

    private lateinit var server: ServerSocket
    private lateinit var base: String
    private val requests = CopyOnWriteArrayList<Req>()

    // The worker's view of the car session.
    @Volatile private var refreshToken = "r0"
    @Volatile private var accessToken = "a0"
    private var rotations = 0
    private val loggedOut = CopyOnWriteArrayList<String>()
    /** No signal: connections are dropped without an answer. */
    @Volatile private var offline = false
    /** What progress reports get back. */
    @Volatile private var progressStatus = 200
    private val media = ByteArray(300_000) { (it * 31 % 251).toByte() }
    private val conversionId = "47683f27-9dff-4ac3-93e2-40f09b40a517"
    private val conversion = "/api/v1/transcode/$conversionId"
    private val nativePath = "$conversion/native/aB_-22/index.m3u8"
    private val encryptedId = "86bc9249-6f93-4128-bfaf-ac42c3e234fc"
    private val renewalPath = "/api/v1/playback/session/$encryptedId/renew"
    @Volatile private var renewalStatus = 200
    @Volatile private var onRenewal: (JSONObject) -> Unit = {}

    private fun decryption() = JSONObject().put("source_object_id", "obj-1").put("cipher_suite", "aes256_gcm_v1")
        .put("chunk_size_bytes", 1_048_576).put("plaintext_size_bytes", 10).put("ciphertext_size_bytes", 90)
        .put("file_salt_b64", "AAAAAAAAAAAAAAAAAAAAAA==").put("file_key_b64", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")

    private open class UnusedLoopback : CarLoopback {
        override fun registerEncrypted(link: S3PlaybackLink, params: DecryptionParams, contentType: String): String = error("unexpected S3")
        override fun registerReader(reader: PlaintextRangeReader, size: Long, contentType: String): String = error("unexpected stream")
        override fun unregister(url: String) = Unit
    }

    private fun handle(req: Req): Triple<Int, Map<String, String>, ByteArray> {
        val bearer = req.headers["authorization"]?.removePrefix("Bearer ")
        fun json(status: Int, body: JSONObject) = Triple(status, mapOf("Content-Type" to "application/json"), body.toString().toByteArray())
        fun unauthorized() = json(401, JSONObject().put("message", "invalid token"))
        return when {
            req.method == "POST" && req.path == "/api/v1/auth/refresh" -> {
                if (JSONObject(req.body).getString("refresh_token") != refreshToken) return unauthorized()
                rotations++
                refreshToken = "r$rotations"
                accessToken = "a$rotations"
                json(200, JSONObject().put("access_token", accessToken).put("refresh_token", refreshToken).put("expires_in_secs", 900))
            }
            req.method == "POST" && req.path == "/api/v1/auth/logout" -> {
                loggedOut += bearer.orEmpty()
                Triple(204, emptyMap(), ByteArray(0))
            }
            bearer != accessToken -> unauthorized()
            req.method == "POST" && req.path == renewalPath -> {
                val renewed = JSONObject().put("session_id", encryptedId).put("stream_url", "https://bucket.example/obj?sig=2")
                    .put("decryption", decryption()).put("expires_at", "2099-01-01T00:00:00Z")
                onRenewal(renewed)
                json(renewalStatus, renewed)
            }
            req.method == "DELETE" && req.path.endsWith(conversion) -> Triple(204, emptyMap(), ByteArray(0))
            req.method == "POST" && req.path.endsWith("/api/v1/playback/session") -> {
                val body = JSONObject(req.body)
                assertTrue(body.getJSONObject("capabilities").getBoolean("supports_s3_direct_decrypt"))
                val res = JSONObject().put("session_id", "s1").put("duration_ms", 180_000).put("subtitles", org.json.JSONArray())
                when (body.getString("item_id")) {
                    "local" -> res.put("media_file_id", "f-local").put("delivery", "worker_stream").put("stream_url", "/api/v1/stream/f-local")
                    "encrypted" -> res.put("media_file_id", "f-enc").put("delivery", "s3_direct").put("stream_url", "https://bucket.example/obj?sig=1")
                        .put("session_id", encryptedId).put("content_type", "audio/mpeg").put("decryption", decryption())
                        .put("expires_at", "1970-01-01T00:33:20.500Z")
                    "plain-s3" -> res.put("media_file_id", "f-s3").put("delivery", "s3_direct").put("stream_url", "https://bucket.example/plain?sig=1").put("decryption", JSONObject.NULL)
                    else -> {
                        res.put("session_id", conversionId).put("media_file_id", "f-hls").put("delivery", "worker_hls")
                            .put("stream_url", "$conversion/index.m3u8").put("stream_start_ms", 7_000)
                        when (body.getString("item_id")) {
                            "missing" -> Unit
                            "foreign" -> res.put("native_hls_url", "https://other.example$nativePath")
                            "another-session" -> res.put("native_hls_url", nativePath.replace(conversionId, "different"))
                            "traversal" -> res.put("native_hls_url", nativePath.replace("aB_-22", "%2e%2e"))
                            "query" -> res.put("native_hls_url", "$nativePath?extra=true")
                            else -> res.put("native_hls_url", nativePath)
                        }
                    }
                }
                json(200, res)
            }
            req.method == "GET" && req.path == "/api/v1/stream/f-local" -> {
                val (start, end) = req.headers["range"]!!.removePrefix("bytes=").split("-").map { it.toInt() }
                val last = minOf(end, media.size - 1)
                Triple(206, mapOf("Content-Range" to "bytes $start-$last/${media.size}"), media.copyOfRange(start, last + 1))
            }
            req.method == "PUT" && req.path.startsWith("/api/v1/progress/") -> json(progressStatus, JSONObject())
            else -> json(404, JSONObject().put("message", "no route"))
        }
    }

    @Before
    fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val sock = runCatching { server.accept() }.getOrNull() ?: break
                if (offline) {
                    sock.close()
                    continue
                }
                thread(isDaemon = true) {
                    sock.use { s ->
                        val req = read(BufferedInputStream(s.getInputStream())) ?: return@use
                        requests += req
                        val (status, headers, body) = synchronized(this) { handle(req) }
                        val head = StringBuilder("HTTP/1.1 $status X\r\n")
                        (headers + mapOf("Content-Length" to body.size.toString(), "Connection" to "close")).forEach { (k, v) -> head.append("$k: $v\r\n") }
                        head.append("\r\n")
                        s.getOutputStream().apply { write(head.toString().toByteArray()); write(body); flush() }
                    }
                }
            }
        }
        base = "http://127.0.0.1:${server.localPort}"
    }

    @After
    fun stop() = server.close()

    private fun read(ins: InputStream): Req? {
        val head = ByteArrayOutputStream()
        while (!head.toString().endsWith("\r\n\r\n")) {
            val b = ins.read()
            if (b < 0) return null
            head.write(b)
        }
        val lines = head.toString().trimEnd().split("\r\n")
        val (method, path) = lines[0].split(" ").let { it[0] to it[1] }
        val headers = lines.drop(1).associate { it.substringBefore(':').trim().lowercase() to it.substringAfter(':').trim() }
        val len = headers["content-length"]?.toInt() ?: 0
        val body = ByteArray(len).also { var off = 0; while (off < len) off += ins.read(it, off, len - off) }
        return Req(method, path, headers, String(body))
    }

    private class MemoryStore(var value: CarCredentials?) : CarCredentialStore {
        override fun load() = value
        override fun save(credentials: CarCredentials?) { value = credentials }
    }

    private class Clock(var now: Long = 1_000_000) : () -> Long {
        override fun invoke() = now
    }

    private fun creds(refresh: String = "r0") = CarCredentials(base, refresh, "phone-1", "$base|user|main")

    @Test fun credentialsRoundTripThroughJson() {
        val c = creds()
        assertEquals(c, CarCredentials.fromJson(c.toJson()))
        assertEquals(c.copy(deviceId = null), CarCredentials.fromJson(c.copy(deviceId = null).toJson()))
        assertNull(CarCredentials.fromJson("not json"))
    }

    @Test fun refreshesWhenNeededAndSavesEachRotation() {
        val store = MemoryStore(null)
        val clock = Clock()
        val auth = CarAuth(store, clock)
        assertNull("nothing linked yet", auth.session())

        auth.link(creds(), "a0", 900)
        assertEquals("a0", auth.session()!!.accessToken)
        assertEquals("phone-1", auth.session()!!.deviceId)
        assertEquals(0, rotations)

        clock.now += 850_000 // inside the one-minute margin
        assertEquals("a1", auth.session()!!.accessToken)
        assertEquals("r1", store.value!!.refreshToken)
        assertEquals("$base|user|main", auth.linkKey())

        clock.now += 900_000
        assertEquals("a2", auth.session()!!.accessToken)
        assertEquals("r2", store.value!!.refreshToken)

        // Signed out elsewhere: the next refresh is refused, and the car forgets the session.
        refreshToken = "revoked"
        clock.now += 900_000
        assertNull(auth.session())
        assertNull(store.value)
    }

    @Test fun linkingAgainSignsOutThePreviousSessionAndSignOutForgets() {
        val store = MemoryStore(null)
        val auth = CarAuth(store, Clock())
        auth.link(creds(), "a0", 900)
        auth.link(creds("r-new").copy(linkKey = "$base|user|kid"), "a-new", 900)
        assertEquals(listOf("a0"), loggedOut.toList())
        assertEquals("$base|user|kid", auth.linkKey())
        assertEquals("a-new", auth.session()!!.accessToken)

        auth.signOut()
        assertEquals(listOf("a0", "a-new"), loggedOut.toList())
        assertNull(store.value)
        assertNull(auth.session())
    }

    @Test fun workerStreamPlaysThroughTheLoopbackWithAFreshTokenPerRange() {
        val clock = Clock()
        val auth = CarAuth(MemoryStore(null), clock).apply { link(creds(), "a0", 900) }
        val loopback = LoopbackDecryptServer()
        loopback.start()
        try {
            val client = CarPlaybackClient({ auth.session() }, object : CarLoopback {
                override fun unregister(url: String) = loopback.unregister(url)
                override fun registerEncrypted(link: S3PlaybackLink, params: DecryptionParams, contentType: String) = error("not encrypted")
                override fun registerReader(reader: PlaintextRangeReader, size: Long, contentType: String) =
                    loopback.registerReader(reader, size, contentType, windowBytes = 65_536)
            })
            val source = client.open("local", 5_000)
            assertEquals("worker_stream", source.delivery)
            assertEquals(180_000L, source.durationMs)
            assertTrue(source.url.startsWith("http://127.0.0.1:${loopback.port}/stream/"))
            val session = requests.first { it.path == "/api/v1/playback/session" }
            assertEquals(5_000, JSONObject(session.body).getInt("start_position_ms"))

            val head = get(source.url, "bytes=0-99")
            assertEquals(206, head.first)
            assertArrayEquals(media.copyOfRange(0, 100), head.second)

            // The access token expires mid-drive; the next range refreshes it.
            clock.now += 3_600_000
            val tail = get(source.url, "bytes=200000-")
            assertEquals(206, tail.first)
            assertArrayEquals(media.copyOfRange(200_000, media.size), tail.second)
            assertEquals(1, rotations)
            val streamTokens = requests.filter { it.path == "/api/v1/stream/f-local" }.map { it.headers["authorization"] }.toSet()
            assertEquals(setOf("Bearer a0", "Bearer a1"), streamTokens)
            source.close()
            assertEquals(404, get(source.url, "bytes=0-99").first)
        } finally {
            loopback.stop()
        }
    }

    @Test fun encryptedS3GoesToTheDecryptorAndSignInIsRequired() {
        val auth = CarAuth(MemoryStore(null), Clock()).apply { link(creds(), "a0", 900) }
        val registered = CopyOnWriteArrayList<Pair<String, DecryptionParams>>()
        val client = CarPlaybackClient({ auth.session() }, object : UnusedLoopback() {
            override fun registerEncrypted(link: S3PlaybackLink, params: DecryptionParams, contentType: String): String {
                assertEquals("audio/mpeg", contentType)
                registered += link.url() to params
                return "http://127.0.0.1:1/stream/enc"
            }
        }, clock = Clock())
        assertEquals("http://127.0.0.1:1/stream/enc", client.open("encrypted", null).url)
        assertEquals("https://bucket.example/obj?sig=1", registered.single().first)
        assertEquals("obj-1", registered.single().second.sourceObjectId)
        assertEquals(10L, registered.single().second.plaintextSize)
        assertEquals("https://bucket.example/plain?sig=1", client.open("plain-s3", null).url)
        val none = CarPlaybackClient({ null }, UnusedLoopback())
        try {
            none.open("local", null)
            fail("no session")
        } catch (_: CarBrowseException.NotSignedIn) {
        }
    }

    private class CapturingLoopback : UnusedLoopback() {
        lateinit var captured: S3PlaybackLink
        override fun registerEncrypted(link: S3PlaybackLink, params: DecryptionParams, contentType: String): String {
            captured = link
            return "http://127.0.0.1:1/stream/enc"
        }
    }

    @Test fun renewsBeforeExpiryWithTheRotatedTokenAndKeepsTheNewLink() {
        val clock = Clock()
        val auth = CarAuth(MemoryStore(null), clock).apply { link(creds(), "a0", 900) }
        val loopback = CapturingLoopback()
        val client = CarPlaybackClient(auth::session, loopback, owner = auth::linkKey, clock = clock)
        client.open("encrypted", null).use {
            clock.now = 1_998_499
            assertEquals("https://bucket.example/obj?sig=1", loopback.captured.url())
            clock.now++
            repeat(2) { assertEquals("https://bucket.example/obj?sig=2", loopback.captured.url()) }
            assertEquals(listOf("Bearer a1"), requests.filter { it.path == renewalPath }.map { it.headers["authorization"] })
        }
    }

    @Test fun renewalCannotFollowASwitchOrAReplacedFile() {
        val linked = CarSession(base, "a0", "car", "main")
        val current = AtomicReference(linked)
        val loopback = CapturingLoopback()
        val client = CarPlaybackClient(current::get, loopback, owner = { current.get().linkKey }, clock = Clock(2_000_000))
        client.open("encrypted", null).use {
            current.set(linked.copy(linkKey = "kids"))
            assertThrows(CarBrowseException.NotSignedIn::class.java) { loopback.captured.url() }
            current.set(linked.copy(baseUrl = "$base/other"))
            assertThrows(CarBrowseException.NotSignedIn::class.java) { loopback.captured.url() }
            assertTrue(requests.none { it.path.endsWith("/renew") })
            current.set(linked)
            renewalStatus = 403
            assertThrows(CarBrowseException.Http::class.java) { loopback.captured.url() }
            renewalStatus = 200
            onRenewal = { it.put("session_id", conversionId) }
            assertThrows(CarPlaybackException::class.java) { loopback.captured.url() }
            onRenewal = { it.getJSONObject("decryption").put("source_object_id", "replaced") }
            assertThrows(CarPlaybackException::class.java) { loopback.captured.url() }
            onRenewal = { it.getJSONObject("decryption").put("file_key_b64", "changed") }
            assertThrows(CarPlaybackException::class.java) { loopback.captured.url() }
            onRenewal = { it.put("stream_url", "file:///replacement") }
            assertThrows(CarPlaybackException::class.java) { loopback.captured.url() }
            onRenewal = { current.set(linked.copy(linkKey = "kids")) }
            assertThrows(CarBrowseException.NotSignedIn::class.java) { loopback.captured.url() }
            assertEquals(6, requests.count { it.path == renewalPath })
        }
    }

    @Test fun scopedConversionUsesFileTimeAndClosesWithFreshCredentials() {
        val clock = Clock()
        val auth = CarAuth(MemoryStore(null), clock).apply { link(creds(), "a0", 900) }
        val client = CarPlaybackClient({ auth.session() }, UnusedLoopback(), owner = auth::linkKey)
        client.open("converted", 8_000, "f-hls").use { source ->
            assertEquals(base + nativePath, source.url)
            assertEquals(1_000L, source.relativePosition(8_000))
            assertEquals(180_000L, source.durationMs)
            assertEquals("f-hls", JSONObject(requests.single().body).getString("media_file_id"))
            clock.now += 3_600_000
            source.close()
        }
        val release = requests.single { it.method == "DELETE" }
        assertEquals(conversion, release.path)
        assertEquals("Bearer a1", release.headers["authorization"])
    }

    @Test fun conversionStaysOnItsWorkerAndRejectsUnscopedLinks() {
        var session = CarSession("$base/prism/", "a0", null)
        val client = CarPlaybackClient({ session }, UnusedLoopback())
        val source = client.open("converted", null)
        assertEquals("$base/prism$nativePath", source.url)
        val invalid = listOf("missing", "foreign", "another-session", "traversal", "query")
        for (item in invalid) {
            try {
                client.open(item, null)
                fail("accepted $item link")
            } catch (_: CarPlaybackException) {}
        }
        session = session.copy(baseUrl = "$base/another")
        source.close()
        assertEquals(List(invalid.size) { "/prism$conversion" }, requests.filter { it.method == "DELETE" }.map { it.path })
    }

    @Test fun sourceAndQueuedProgressCannotFollowAnotherProfile() {
        var profile = "main"
        val store = MemoryPendingProgressStore()
        val client = queuedCar(store) { profile }
        val source = client.open("converted", null)
        profile = "kids"
        client.reportProgress("converted", 9_000, source.durationMs, 1f, false, sourceOwner = source.ownerKey)
        source.close()
        assertEquals(listOf("main"), ProgressQueue(store).pending().map { it.owner })
        assertNull(client.replayProgress())
        assertEquals(1, requests.size)
        profile = "main"
        assertEquals(ProgressFlush(sent = 1), client.replayProgress())
        assertEquals(9_000, JSONObject(progressPuts().single().body).getInt("position_ms"))
        assertTrue(ProgressQueue(store).pending().isEmpty())
    }

    @Test fun changedCredentialsCannotBeUsedDuringAnOpenOrAReport() {
        val client = CarPlaybackClient({ CarSession(base, "a0", "car", "kids") }, UnusedLoopback(), owner = { "main" })
        try {
            client.open("converted", null)
            fail("used another profile's token")
        } catch (_: CarBrowseException.NotSignedIn) {}
        try {
            client.reportProgress("converted", 5_000, 10_000, 1f, false)
            fail("reported to another profile")
        } catch (_: CarBrowseException.NotSignedIn) {}
        assertTrue(requests.isEmpty())
    }

    @Test fun progressReportsMatchTheWebPlayer() {
        val auth = CarAuth(MemoryStore(null), Clock()).apply { link(creds(), "a0", 900) }
        val client = CarPlaybackClient({ auth.session() }, UnusedLoopback())
        client.reportProgress("book-1", 45_000, 180_000, 1.25f, completed = false)
        client.reportProgress("book-1", 180_000, 180_000, 1f, completed = true)
        client.reportProgress("stream-1", 12_000, null, 1f, completed = false)
        val puts = requests.filter { it.method == "PUT" }
        assertEquals(listOf("/api/v1/progress/book-1", "/api/v1/progress/book-1", "/api/v1/progress/stream-1"), puts.map { it.path })
        val first = JSONObject(puts[0].body)
        assertEquals(45_000, first.getInt("position_ms"))
        assertEquals(0.25, first.getDouble("percent_complete"), 1e-9)
        assertEquals(1.25, first.getDouble("playback_rate"), 1e-6)
        assertEquals(false, first.getBoolean("completed"))
        assertEquals(1.0, JSONObject(puts[1].body).getDouble("percent_complete"), 1e-9)
        assertEquals(true, JSONObject(puts[1].body).getBoolean("completed"))
        assertEquals(0.0, JSONObject(puts[2].body).getDouble("percent_complete"), 1e-9)
        assertNotEquals(0, puts.size)
    }

    @Test fun progressClockReportsEveryTenSecondsAndOnEveryChange() {
        val c = CarProgressClock(10_000)
        assertTrue(c.shouldReport(0, playing = true, force = false))
        assertTrue(!c.shouldReport(5_000, playing = true, force = false))
        assertTrue(c.shouldReport(10_000, playing = true, force = false))
        assertTrue(!c.shouldReport(25_000, playing = false, force = false))
        assertTrue("a pause, skip or seek reports at once", c.shouldReport(25_001, playing = false, force = true))
        assertTrue(!c.shouldReport(30_000, playing = true, force = false))
    }

    private fun queuedCar(store: PendingProgressStore, owner: () -> String?): CarPlaybackClient {
        val auth = CarAuth(MemoryStore(null), Clock()).apply { link(creds(), "a0", 900) }
        return CarPlaybackClient(
            { auth.session()?.copy(linkKey = owner()) },
            UnusedLoopback(),
            timeoutMs = 2_000,
            owner = owner,
            progressQueue = ProgressQueue(store),
        )
    }

    private fun progressPuts() = requests.filter { it.method == "PUT" }

    @Test fun offlineReportsAreKeptWithTheirTimeAndReplayedOldestFirst() {
        val store = MemoryPendingProgressStore()
        val client = queuedCar(store) { "$base|user|main" }
        val t0 = 1_800_000_000_000L

        offline = true
        client.reportProgress("book", 10_000, 100_000, 1f, completed = false, recordedAtMs = t0)
        client.reportProgress("song", 2_000, 4_000, 1f, completed = false, recordedAtMs = t0 + 5_000)
        client.reportProgress("book", 30_000, 100_000, 1f, completed = false, recordedAtMs = t0 + 10_000)
        assertEquals(0, progressPuts().size)
        val queued = ProgressQueue(store).pending()
        assertEquals("only the newest write per item, oldest first", listOf("song", "book"), queued.map { it.itemId })
        assertEquals(30_000L, queued.last().positionMs)

        // Back in coverage: the next report sends the backlog first, each with its own time.
        offline = false
        client.reportProgress("podcast", 500, 1_000, 1f, completed = false, recordedAtMs = t0 + 60_000)
        val sent = progressPuts()
        assertEquals(listOf("/api/v1/progress/song", "/api/v1/progress/book", "/api/v1/progress/podcast"), sent.map { it.path })
        assertEquals(
            listOf("2027-01-15T08:00:05Z", "2027-01-15T08:00:10Z", "2027-01-15T08:01:00Z").map { it.removeSuffix("Z") + ".000Z" },
            sent.map { JSONObject(it.body).getString("client_updated_at") },
        )
        assertEquals(30_000, JSONObject(sent[1].body).getInt("position_ms"))
        assertEquals(0.3, JSONObject(sent[1].body).getDouble("percent_complete"), 1e-9)
        assertTrue(ProgressQueue(store).pending().isEmpty())
    }

    @Test fun replaySendsOnlyTheLinkedProfilesWrites() {
        val store = MemoryPendingProgressStore()
        var owner = "$base|user|main"
        val client = queuedCar(store) { owner }
        offline = true
        client.reportProgress("main-book", 1, 10, 1f, completed = false)
        owner = "$base|user|kids"
        client.reportProgress("kids-book", 1, 10, 1f, completed = false)

        offline = false
        assertEquals(ProgressFlush(sent = 1), client.replayProgress())
        assertEquals(listOf("/api/v1/progress/kids-book"), progressPuts().map { it.path })
        assertEquals("kept until that profile is linked again", listOf("$base|user|main"), ProgressQueue(store).pending().map { it.owner })
        assertNull(client.replayProgress())
    }

    @Test fun refusedWritesAreDroppedAndBusyOnesKept() {
        val store = MemoryPendingProgressStore()
        val client = queuedCar(store) { "$base|user|main" }
        offline = true
        client.reportProgress("gone", 1, 10, 1f, completed = false)
        offline = false

        progressStatus = 503
        assertEquals(ProgressFlush(kept = 1), client.replayProgress())
        progressStatus = 404
        assertEquals(ProgressFlush(dropped = 1), client.replayProgress())
        try {
            client.reportProgress("gone", 2, 10, 1f, completed = false)
            fail("a refusal isn't queued")
        } catch (e: CarBrowseException.Http) {
            assertEquals(404, e.status)
        }
        assertTrue(ProgressQueue(store).pending().isEmpty())
    }

    @Test fun theQueueSurvivesARestartOnDisk() {
        val dir = java.nio.file.Files.createTempDirectory("prism-progress").toFile()
        try {
            val file = java.io.File(dir, "pending.json")
            val entry = PendingProgress("o", "i", 5, 0.5, 1.5, false, 1_800_000_000_250L)
            ProgressQueue(FilePendingProgressStore(file)).enqueue(entry)
            assertEquals(listOf(entry), ProgressQueue(FilePendingProgressStore(file)).pending())
            assertEquals("2027-01-15T08:00:00.250Z", PendingProgress.timestamp(entry.recordedAtMs))
            ProgressQueue(FilePendingProgressStore(file)).removeSupersededBy(entry)
            assertTrue("an empty queue leaves no file", !file.exists())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test fun retryableErrors() {
        assertTrue(ProgressQueue.isRetryable(java.net.ConnectException("refused")))
        assertTrue(ProgressQueue.isRetryable(CarBrowseException.NotSignedIn()))
        for (s in listOf(408, 429, 500, 503)) assertTrue(ProgressQueue.isRetryable(CarBrowseException.Http(s, "")))
        for (s in listOf(400, 403, 404)) assertTrue(!ProgressQueue.isRetryable(CarBrowseException.Http(s, "")))
    }

    private fun get(url: String, range: String): Pair<Int, ByteArray> {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.setRequestProperty("Range", range)
        return try {
            conn.responseCode to (if (conn.responseCode < 400) conn.inputStream else conn.errorStream).use { it.readBytes() }
        } finally {
            conn.disconnect()
        }
    }
}
