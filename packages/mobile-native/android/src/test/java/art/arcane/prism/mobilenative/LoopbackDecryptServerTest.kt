package art.arcane.prism.mobilenative

import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.SocketException
import java.net.URL
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/** End-to-end: fake ranged S3 → Kotlin loopback decryptor → HTTP client, plus the offline vault. */
class LoopbackDecryptServerTest {
    @get:Rule val tmp = TemporaryFolder()

    private lateinit var s3: ServerSocket
    private val objects = Collections.synchronizedMap(HashMap<String, ByteArray>())
    private val s3Ranges = Collections.synchronizedList(ArrayList<String?>())
    private val authorizedRequests = AtomicInteger()
    @Volatile private var etag = "original"
    private val vectors = loadVectors()

    /** Minimal ranged object store standing in for S3/MinIO presigned GETs; records every Range header. */
    @Before fun startFakeS3() {
        s3 = ServerSocket()
        s3.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0))
        Thread({
            while (!s3.isClosed) {
                val client = try { s3.accept() } catch (_: SocketException) { break }
                Thread { client.use { serveS3(it) } }.apply { isDaemon = true }.start()
            }
        }, "fake-s3").apply { isDaemon = true }.start()
    }

    private fun serveS3(socket: java.net.Socket) {
        val reader = socket.getInputStream().bufferedReader(Charsets.ISO_8859_1)
        val requestLine = reader.readLine() ?: return
        var range: String? = null
        while (true) {
            val line = reader.readLine() ?: break
            if (line.isEmpty()) break
            if (line.lowercase().startsWith("range:")) range = line.substringAfter(':').trim()
            if (line.startsWith("authorization:", ignoreCase = true)) authorizedRequests.incrementAndGet()
        }
        val path = requestLine.split(' ')[1].substringBefore('?')
        s3Ranges.add(range)
        val out = socket.getOutputStream()
        val obj = objects[path]
        if (obj == null) {
            val status = when (path) {
                "/busy" -> 503
                "/expired" -> 401
                else -> 403
            }
            out.write("HTTP/1.1 $status Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
        } else {
            val parsed = ByteRange.parse(range, obj.size.toLong())
            if (path != "/whole" && range != null && parsed is ByteRange.Satisfiable) {
                val body = obj.copyOfRange(parsed.start.toInt(), parsed.end.toInt() + 1)
                val length = if (path == "/extra") "" else "Content-Length: ${body.size}\r\n"
                out.write(("HTTP/1.1 206 Partial Content\r\n$length" +
                    "ETag: \"$etag\"\r\nContent-Range: bytes ${parsed.start}-${parsed.end}/${obj.size}\r\nConnection: close\r\n\r\n").toByteArray())
                out.write(body)
                if (path == "/extra") out.write(0)
            } else {
                out.write("HTTP/1.1 200 OK\r\nContent-Length: ${obj.size}\r\nConnection: close\r\n\r\n".toByteArray())
                out.write(obj)
            }
        }
        out.flush()
    }

    @After fun stopFakeS3() = s3.close()

    private fun s3Url(path: String) = "http://127.0.0.1:${s3.localPort}$path?X-Amz-Signature=test"

    private data class Resp(val status: Int, val headers: Map<String, String>, val body: ByteArray)

    private fun get(url: String, range: String? = null): Resp {
        val c = URL(url).openConnection() as HttpURLConnection
        try {
            c.useCaches = false
            range?.let { c.setRequestProperty("Range", it) }
            val status = c.responseCode
            val body = (if (status < 400) c.inputStream else c.errorStream)?.use { it.readBytes() } ?: ByteArray(0)
            val headers = c.headerFields.filterKeys { it != null }.mapKeys { it.key.lowercase() }.mapValues { it.value.first() }
            return Resp(status, headers, body)
        } finally {
            c.disconnect()
        }
    }

    @Test fun rawAudioRetriesOnlyTheDeniedWindowAndChecksTheOriginalFileAndOwner() {
        val track = ByteArray(32) { it.toByte() }
        objects["/old"] = track
        objects["/new"] = track
        val active = AtomicBoolean(true)
        val renewals = AtomicInteger()
        val link = S3PlaybackLink(SignedS3Url(s3Url("/old"))) {
            renewals.incrementAndGet()
            SignedS3Url(s3Url("/new"))
        }
        val reader = RawS3RangeReader(link, 5_000, active::get)
        val server = LoopbackDecryptServer(windowChunks = 1)
        try {
            server.start()
            val url = server.registerReader(reader, reader.size, "audio/mpeg", windowBytes = 8)
            objects.remove("/old")
            val result = get(url, "bytes=12-17")
            assertEquals(206, result.status)
            assertArrayEquals(track.copyOfRange(12, 18), result.body)
            assertEquals(listOf("bytes=0-0", "bytes=12-15", "bytes=12-15", "bytes=16-17"), s3Ranges)
            assertEquals(0, authorizedRequests.get())
            objects["/new"] = track + 32.toByte()
            assertEquals(502, get(url, "bytes=12-17").status)
            objects["/new"] = track.reversedArray()
            etag = "replacement"
            assertEquals(502, get(url, "bytes=12-17").status)
            active.set(false)
            assertEquals(502, get(url, "bytes=12-17").status)
            assertEquals(6, s3Ranges.size)
            assertEquals(1, renewals.get())
        } finally {
            server.stop()
        }
    }

    @Test fun rawAudioRejectsFullResponsesAndStopsAfterOneRenewal() {
        objects["/whole"] = byteArrayOf(1, 2, 3)
        val renewals = AtomicInteger()
        for (path in listOf("/whole", "/expired")) {
            val link = S3PlaybackLink(SignedS3Url(s3Url(path))) {
                renewals.incrementAndGet()
                SignedS3Url(s3Url("/denied"))
            }
            try {
                RawS3RangeReader(link, 5_000) { true }
                fail("invalid storage response accepted")
            } catch (_: CarPlaybackException) {
                assertEquals("/whole", path)
            } catch (_: PrismCryptException) {
                assertEquals("/expired", path)
            }
        }
        assertEquals(1, renewals.get())
        assertEquals(List(3) { "bytes=0-0" }, s3Ranges)
    }

    @Test fun closingDuringTheFirstReadDiscardsItsBytes() {
        val server = LoopbackDecryptServer()
        try {
            server.start()
            lateinit var url: String
            val reader = PlaintextRangeReader { _, _ ->
                server.unregister(url)
                byteArrayOf(123)
            }
            url = server.registerReader(reader, 1, "audio/mpeg")
            assertEquals(404, get(url).status)
        } finally {
            server.stop()
        }
    }

    @Test fun servesDecryptedRangesFetchingOnlyAlignedCiphertext() {
        val v = vectors.first { it.name == "multi_chunk_partial_tail" } // 5000 B, 1024 B chunks
        objects["/bucket/track.flac.enc"] = v.ciphertext
        val server = LoopbackDecryptServer(windowChunks = 2)
        try {
            assertTrue(server.start() > 0)
            val url = server.register(s3Url("/bucket/track.flac.enc"), v.params(), "audio/flac")
            assertTrue(url.startsWith("http://127.0.0.1:"))
            val plain = v.plaintext
            val stride = 1024 + 16

            val r = get(url, "bytes=1000-2100")
            assertEquals(206, r.status)
            assertEquals("bytes 1000-2100/5000", r.headers["content-range"])
            assertEquals("audio/flac", r.headers["content-type"])
            assertArrayEquals(plain.copyOfRange(1000, 2101), r.body)
            assertEquals(listOf("bytes=64-${64 + 2 * stride - 1}", "bytes=${64 + 2 * stride}-${64 + 3 * stride - 1}"), s3Ranges.toList())

            val before = s3Ranges.size
            val tail = get(url, "bytes=-100")
            assertEquals(206, tail.status)
            assertArrayEquals(plain.copyOfRange(4900, 5000), tail.body)
            assertEquals(before + 1, s3Ranges.size)
            assertEquals("bytes=${64 + 4 * stride}-${v.ciphertext.size - 1}", s3Ranges.last())

            val full = get(url)
            assertEquals(200, full.status)
            assertEquals("5000", full.headers["content-length"])
            assertArrayEquals(plain, full.body)

            val bad = get(url, "bytes=6000-")
            assertEquals(416, bad.status)
            assertEquals("bytes */5000", bad.headers["content-range"])

            assertEquals(404, get(url.substringBeforeLast('/') + "/deadbeef").status)
        } finally {
            server.stop()
        }
    }

    @Test fun encryptedSeekRejectsLargeWholeResponsesAndChangedSizes() {
        val v = vectors.first { it.name == "default_chunk_two_chunks" }
        val plain = patternPlaintext(18 * v.chunkSize)
        val encrypted = PrismCrypt.encryptAll(v.fileKey(), plain)
        val params = v.params().copy(ciphertextSize = encrypted.size.toLong(), plaintextSize = plain.size.toLong())
        val server = LoopbackDecryptServer()
        try {
            server.start()
            fun seek(path: String): Resp {
                objects[path] = if (path == "/resized") encrypted + 0.toByte() else encrypted
                return get(server.register(s3Url(path), params, "video/mp4"), "bytes=-32")
            }
            val good = seek("/range")
            assertEquals(206, good.status)
            assertArrayEquals(plain.copyOfRange(plain.size - 32, plain.size), good.body)
            for (path in listOf("/whole", "/resized", "/extra")) {
                assertEquals(path, 502, seek(path).status)
            }
            assertEquals(4, s3Ranges.size)
        } finally {
            server.stop()
        }
    }

    @Test fun concurrentRangesShareOneRenewalAndReuseItAcrossRequests() {
        val vector = vectors.first { it.name == "multi_chunk_partial_tail" }
        objects["/fresh"] = vector.ciphertext
        val count = AtomicInteger()
        val start = CountDownLatch(1)
        val pool = Executors.newFixedThreadPool(4)
        val link = S3PlaybackLink(SignedS3Url(s3Url("/expired"), 0)) {
            count.incrementAndGet()
            SignedS3Url(s3Url("/fresh"))
        }
        val server = LoopbackDecryptServer()
        try {
            server.start()
            val url = server.register(link, vector.params(), "audio/mpeg")
            val reads = List(4) { index ->
                pool.submit<Resp> {
                    start.await()
                    get(url, "bytes=${index * 1000}-${index * 1000 + 63}")
                }
            }
            start.countDown()
            reads.forEachIndexed { index, read ->
                val response = read.get(10, TimeUnit.SECONDS)
                assertEquals(206, response.status)
                assertArrayEquals(vector.plaintext.copyOfRange(index * 1000, index * 1000 + 64), response.body)
            }
            assertEquals(206, get(url, "bytes=4000-4063").status)
            assertEquals(1, count.get())
            assertEquals(5, s3Ranges.size)
        } finally {
            pool.shutdownNow()
            server.stop()
        }
    }

    @Test fun onlyStorageDenialsRetryOnceAndOnlyWithAChangedUrl() {
        val vector = vectors.first { it.name == "multi_chunk_partial_tail" }
        objects["/whole"] = vector.ciphertext
        val server = LoopbackDecryptServer()
        try {
            server.start()
            fun checkRead(original: String, next: String, renewals: Int, reads: Int, status: Int) {
                val count = AtomicInteger()
                val link = S3PlaybackLink(SignedS3Url(s3Url(original))) {
                    count.incrementAndGet()
                    SignedS3Url(s3Url(next))
                }
                val url = server.register(link, vector.params(), "audio/mpeg\r\nInjected: yes")
                s3Ranges.clear()
                val result = get(url, "bytes=2020-2083")
                assertEquals(status, result.status)
                assertEquals(renewals, count.get())
                assertEquals(reads, s3Ranges.size)
                assertNull(result.headers["injected"])
                if (status == 206) {
                    assertEquals("application/octet-stream", result.headers["content-type"])
                    assertArrayEquals(vector.plaintext.copyOfRange(2020, 2084), result.body)
                }
            }
            checkRead("/expired", "/whole", 1, 2, 206)
            checkRead("/forbidden", "/whole", 1, 2, 206)
            checkRead("/forbidden", "/expired", 1, 2, 502)
            checkRead("/forbidden", "/forbidden", 1, 1, 502)
            checkRead("/busy", "/whole", 0, 1, 502)
        } finally {
            server.stop()
        }
    }

    @Test fun defaultChunkVectorAndUpstreamFailureSurfacesAs502() {
        val v = vectors.first { it.name == "default_chunk_two_chunks" }
        objects["/bucket/movie.mp4.enc"] = v.ciphertext
        val server = LoopbackDecryptServer()
        try {
            server.start()
            val url = server.register(s3Url("/bucket/movie.mp4.enc"), v.params(), "video/mp4")
            val r = get(url, "bytes=65530-65545")
            assertEquals(206, r.status)
            assertArrayEquals(v.plaintext.copyOfRange(65530, 65546), r.body)

            val wrong = v.params().copy(fileKeyB64 = java.util.Base64.getEncoder().encodeToString(ByteArray(32) { 7 }))
            assertEquals(502, get(server.register(s3Url("/bucket/movie.mp4.enc"), wrong, "video/mp4"), "bytes=0-10").status)
            assertEquals(502, get(server.register(s3Url("/bucket/missing"), v.params(), "video/mp4"), "bytes=0-10").status)
        } finally {
            server.stop()
        }
    }

    @Test fun offlineVaultDownloadsDecryptsAndServesWithoutS3() {
        val v = vectors.first { it.name == "odd_chunk_size" }
        objects["/bucket/book.epub.enc"] = v.ciphertext
        val vault = OfflineVault(tmp.newFolder("vault"))
        val params = v.params()
        assertNull(vault.existingCopy(params))

        val file = vault.download(s3Url("/bucket/book.epub.enc"), params, tmp.newFolder("cache"))
        assertArrayEquals(v.plaintext, file.readBytes())
        assertEquals(file, vault.existingCopy(params))
        assertEquals(1 to v.plaintextSize.toLong(), vault.usage())

        val server = LoopbackDecryptServer(vaultLookup = { vault.existingCopy(it) })
        try {
            server.start()
            val expired = S3PlaybackLink(SignedS3Url(s3Url("/bucket/book.epub.enc"), 0)) { error("vault hit renewed") }
            val url = server.register(expired, params, "application/epub+zip")
            val before = s3Ranges.size
            val r = get(url, "bytes=100-2999")
            assertEquals(206, r.status)
            assertArrayEquals(v.plaintext.copyOfRange(100, 3000), r.body)
            assertEquals("vault hit must not touch S3", before, s3Ranges.size)
        } finally {
            server.stop()
        }

        val corrupted = v.ciphertext.copyOf().also { it[it.size / 2] = (it[it.size / 2].toInt() xor 0xFF).toByte() }
        objects["/bucket/corrupt.enc"] = corrupted
        val other = params.copy(sourceObjectId = "corrupt-object")
        try {
            vault.download(s3Url("/bucket/corrupt.enc"), other, tmp.newFolder("cache2"))
            fail("corrupted ciphertext must fail authentication")
        } catch (_: PrismCryptException) {
        }
        assertNull(vault.existingCopy(other))
        assertEquals(1, vault.usage().first)

        assertEquals(1, vault.wipe())
        assertEquals(0, vault.usage().first)
        assertNull(vault.existingCopy(params))
    }
}
