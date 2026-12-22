package art.arcane.prism.mobilenative

import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/**
 * Background offline sync against a stand-in worker and bucket on 127.0.0.1: removals first,
 * downloads in plan order into the vault (decrypted, bit-exact), a resumed download after a cut
 * connection, stopping when WorkManager says so, the space check and the holdings report.
 */
class OfflineSyncTest {
    @get:Rule val tmp = TemporaryFolder()

    private class Req(val method: String, val path: String, val headers: Map<String, String>, val body: String)

    private lateinit var server: ServerSocket
    private lateinit var base: String
    private val requests = CopyOnWriteArrayList<Req>()
    private val reports = CopyOnWriteArrayList<JSONArray>()

    private val key = ByteArray(32) { (it * 7 + 1).toByte() }
    private val salt = ByteArray(32) { (it * 3 + 5).toByte() }
    private val fileKey = PrismCrypt.FileKey(key, salt, PrismCrypt.DEFAULT_CHUNK_SIZE)
    private val plain = mapOf("obj-1" to patternPlaintext(200_000), "obj-2" to ByteArray(90_000) { (it % 13).toByte() })
    private val cipher = plain.mapValues { PrismCrypt.encryptAll(fileKey, it.value) }
    private val objects = mapOf("i1" to "obj-1", "i2" to "obj-2")

    @Volatile private var plan = listOf("m1" to "i1", "m2" to "i2", "m3" to "i3")
    /** Bytes of the next full download of each object to send before dropping the connection. */
    private val cutAt = HashMap<String, Int>()
    @Volatile private var planStatus = 200
    @Volatile private var planOverride: JSONObject? = null
    @Volatile private var allowDownload = true
    private val downloadPath = "/api/v1/offline/devices/phone-1/download"

    private fun handle(req: Req, out: java.io.OutputStream) {
        fun send(status: Int, headers: Map<String, String>, body: ByteArray, declared: Int = body.size) {
            val head = StringBuilder("HTTP/1.1 $status X\r\n")
            (headers + mapOf("Content-Length" to declared.toString(), "Connection" to "close")).forEach { (k, v) -> head.append("$k: $v\r\n") }
            head.append("\r\n")
            out.write(head.toString().toByteArray())
            out.write(body)
            out.flush()
        }
        fun json(status: Int, o: Any) = send(status, mapOf("Content-Type" to "application/json"), o.toString().toByteArray())
        val path = req.path.substringBefore('?')
        when {
            path == "/api/v1/offline/plan" -> {
                if (planStatus != 200) return json(planStatus, JSONObject().put("message", "restarting"))
                planOverride?.let { return json(200, it) }
                val files = JSONArray()
                var total = 0L
                plan.forEach { (mediaId, item) ->
                    val size = objects[item]?.let { plain.getValue(it).size } ?: 1000
                    total += size
                    files.put(JSONObject().put("media_file_id", mediaId).put("item_id", item).put("title", "Title $mediaId")
                        .put("size_bytes", size).put("encrypted", item in objects))
                }
                json(200, JSONObject().put("device_id", "phone-1").put("total_bytes", total).put("files", files))
            }
            path == downloadPath && req.method == "POST" -> {
                if (!allowDownload) return json(403, JSONObject().put("message", "Download revoked"))
                val body = JSONObject(req.body)
                val item = body.getString("item_id")
                if (body.length() != 2 || (body.getString("media_file_id") to item) !in plan) {
                    return json(400, JSONObject().put("message", "Wrong file request"))
                }
                val obj = objects[item]
                if (obj == null) {
                    json(400, JSONObject().put("message", "This file isn't on encrypted S3"))
                } else {
                    json(
                        200,
                        JSONObject().put("delivery", "s3_direct").put("stream_url", "$base/s3/$obj?sig=1").put(
                            "decryption",
                            JSONObject().put("source_object_id", obj).put("cipher_suite", "aes256_gcm_v1")
                                .put("chunk_size_bytes", PrismCrypt.DEFAULT_CHUNK_SIZE)
                                .put("plaintext_size_bytes", plain.getValue(obj).size).put("ciphertext_size_bytes", cipher.getValue(obj).size)
                                .put("file_key_b64", Base64.getEncoder().encodeToString(key)).put("file_salt_b64", Base64.getEncoder().encodeToString(salt)),
                        ),
                    )
                }
            }
            path.startsWith("/s3/") -> {
                val obj = path.removePrefix("/s3/")
                val bytes = cipher.getValue(obj)
                val range = req.headers["range"]
                if (range != null) {
                    val from = range.removePrefix("bytes=").substringBefore('-').toInt()
                    send(206, mapOf("Content-Range" to "bytes $from-${bytes.size - 1}/${bytes.size}"), bytes.copyOfRange(from, bytes.size))
                } else {
                    val cut = synchronized(cutAt) { cutAt.remove(obj) }
                    if (cut != null) send(200, emptyMap(), bytes.copyOfRange(0, cut), declared = bytes.size)
                    else send(200, emptyMap(), bytes)
                }
            }
            path == "/api/v1/offline/devices/phone-1/report" -> {
                reports += JSONObject(req.body).getJSONArray("files")
                json(200, JSONObject())
            }
            else -> json(404, JSONObject().put("message", "no route"))
        }
    }

    @Before
    fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        base = "http://127.0.0.1:${server.localPort}"
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val sock = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    sock.use { s ->
                        val req = read(BufferedInputStream(s.getInputStream())) ?: return@use
                        requests += req
                        runCatching { handle(req, s.getOutputStream()) }
                    }
                }
            }
        }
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

    private val session = { CarSession(base, "tok", "car-companion") }
    private lateinit var vault: OfflineVault
    private lateinit var manifest: OfflineManifest

    private fun engine(free: Long = Long.MAX_VALUE) = OfflineSyncEngine(session, vault, manifest, tmp.root.resolve("partial"), freeBytes = { free })

    @Before
    fun folders() {
        vault = OfflineVault(tmp.newFolder("vault"))
        manifest = OfflineManifest(tmp.root.resolve("sync/manifest.json"))
    }

    private fun vaultBytes(obj: String) = vault.fileForSourceObjectId(obj).readBytes()

    @Test fun switchingProfilesDoesNotForwardThePlanOrReport() {
        plan = listOf("m1" to "i1")
        var current = session().copy(linkKey = "primary")
        val sync = OfflineSyncEngine({ current }, vault, manifest, tmp.root.resolve("partial"))
        val report = sync.run("phone-1", onProgress = { _, _, _ -> current = current.copy(linkKey = "kids", accessToken = "renewed") })
        assertEquals(listOf("GET"), requests.map { it.method })
        assertEquals("session changed", report.stoppedReason)
        assertTrue(report.downloaded.isEmpty() && report.failed.isEmpty())
    }

    @Test fun signOutDuringTransferDoesNotPublishTheFileOrReport() {
        plan = listOf("m1" to "i1")
        var current: CarSession? = session()
        val sync = OfflineSyncEngine({ current }, vault, manifest, tmp.root.resolve("partial"))
        val report = sync.run("phone-1", shouldStop = {
            if (requests.any { it.path.startsWith("/s3/") }) current = null
            false
        })
        assertEquals("session changed", report.stoppedReason)
        assertTrue(reports.isEmpty() && manifest.list().isEmpty())
        assertFalse(vault.fileForSourceObjectId("obj-1").exists())
    }

    @Test fun refreshKeepsThePlanAndReportsWithTheNewToken() {
        plan = listOf("m1" to "i1")
        var current = session().copy(linkKey = "primary")
        val sync = OfflineSyncEngine({ current }, vault, manifest, tmp.root.resolve("partial"))
        val report = sync.run("phone-1", onProgress = { _, _, _ -> current = current.copy(accessToken = "renewed") })
        assertEquals(listOf("m1"), report.downloaded)
        assertEquals(listOf("Bearer tok", "Bearer renewed", "Bearer renewed"), requests.mapNotNull { it.headers["authorization"] })
    }

    @Test fun latePlanCannotClearAnotherSessionsVault() {
        plan = listOf("m1" to "i1")
        engine().run("phone-1")
        plan = emptyList()
        requests.clear()
        val owner = session().copy(linkKey = "primary")
        val sync = OfflineSyncEngine({ if (requests.isEmpty()) owner else owner.copy(deviceId = "new-device") },
            vault, manifest, tmp.root.resolve("partial"))
        val report = sync.run("phone-1")
        assertEquals("session changed", report.stoppedReason)
        assertTrue(report.removed.isEmpty() && !report.retry)
        assertEquals(0, report.heldFiles)
        assertEquals(0L, report.heldBytes)
        assertEquals(1, reports.size)
        assertEquals("m1", manifest.list().single().mediaFileId)
        assertArrayEquals(plain.getValue("obj-1"), vaultBytes("obj-1"))
    }

    @Test fun workerChangeDuringAuthorizationNeverReachesStorage() {
        plan = listOf("m1" to "i1")
        val owner = session().copy(linkKey = "primary")
        val sync = OfflineSyncEngine({ if (requests.any { it.path == downloadPath }) owner.copy(baseUrl = "$base/other") else owner },
            vault, manifest, tmp.root.resolve("partial"))
        val report = sync.run("phone-1")
        assertEquals("session changed", report.stoppedReason)
        assertEquals(2, requests.size)
        assertTrue(manifest.list().isEmpty())
    }

    @Test fun unlinkedTokenChangeWhileReportingHidesTheResult() {
        plan = listOf("m1" to "i1")
        val sync = OfflineSyncEngine({ if (reports.isEmpty()) session() else session().copy(accessToken = "renewed") },
            vault, manifest, tmp.root.resolve("partial"))
        val report = sync.run("phone-1")
        assertEquals("session changed", report.stoppedReason)
        assertEquals(1, reports.size)
        assertTrue(report.downloaded.isEmpty() && report.heldFiles == 0 && !report.retry)
    }

    @Test fun firstSyncCanDownloadBeforeThePartialDirectoryExists() {
        plan = listOf("m1" to "i1")
        val partial = tmp.root.resolve("sync/partial")
        assertFalse(partial.exists())
        val report = OfflineSyncEngine(session, vault, manifest, partial).run("phone-1")
        assertTrue(report.failed.toString(), report.failed.isEmpty())
        assertEquals(listOf("m1"), report.downloaded)
        assertArrayEquals(plain["obj-1"], vaultBytes("obj-1"))
    }

    @Test fun blockedDownloadFolderDoesNotReportLowSpace() {
        plan = listOf("m1" to "i1")
        val partial = tmp.newFile("partial")
        val report = OfflineSyncEngine(session, vault, manifest, partial).run("phone-1")
        assertEquals("Couldn't create the offline download folder", report.failed.single().error)
        assertTrue(requests.none { it.path.startsWith("/s3/") })
        assertTrue(partial.isFile)
    }

    @Test fun downloadsThePlanInOrderAndReportsWhatItHolds() {
        val report = engine().run("phone-1")
        assertEquals(listOf("m1", "m2"), report.downloaded)
        assertArrayEquals(plain["obj-1"], vaultBytes("obj-1"))
        assertArrayEquals(plain["obj-2"], vaultBytes("obj-2"))
        assertEquals(listOf("m3"), report.failed.map { it.mediaFileId })
        assertTrue(report.failed.single().error.contains("isn't on encrypted S3"))
        assertFalse(report.retry)
        assertNull(report.stoppedReason)
        assertEquals(2, report.heldFiles)
        assertEquals(290_000L, report.heldBytes)
        val reported = reports.last()
        assertEquals(setOf("m1", "m2"), (0 until reported.length()).map { reported.getJSONObject(it).getString("media_file_id") }.toSet())
        val downloads = requests.filter { it.path == downloadPath }.map { JSONObject(it.body).getString("media_file_id") }
        assertEquals("plan order", listOf("m1", "m2", "m3"), downloads)

        // Nothing changed: the second run fetches nothing.
        requests.clear()
        val again = engine().run("phone-1")
        assertTrue(again.downloaded.isEmpty())
        assertEquals(listOf("m3"), requests.filter { it.path == downloadPath }.map { JSONObject(it.body).getString("media_file_id") })
    }

    @Test fun repairsOnlyMissingOrTruncatedCopiesAndReportsFailedRepairsAsAbsent() {
        plan = listOf("m1" to "i1", "m2" to "i2")
        engine().run("phone-1")
        assertTrue(vault.remove("obj-1"))
        val repaired = engine().run("phone-1")
        assertEquals(listOf("m1"), repaired.downloaded)
        assertArrayEquals(plain["obj-1"], vaultBytes("obj-1"))
        vault.fileForSourceObjectId("obj-2").writeBytes(byteArrayOf(42))
        allowDownload = false
        val denied = engine().run("phone-1")
        assertEquals("Download revoked", denied.failed.single().error)
        assertEquals(1, denied.heldFiles)
        assertEquals(200_000L, denied.heldBytes)
        assertEquals(1, reports.last().length())
        assertEquals("m1", reports.last().getJSONObject(0).getString("media_file_id"))
        allowDownload = true
        assertEquals(listOf("m2"), engine().run("phone-1").downloaded)
        assertArrayEquals(plain["obj-2"], vaultBytes("obj-2"))
    }

    @Test fun aChangedSizeInThePlanReplacesAnIntactCopy() {
        plan = listOf("m1" to "i1")
        engine().run("phone-1")
        plan = listOf("m1" to "i2")
        val report = engine().run("phone-1")
        assertEquals(listOf("m1"), report.downloaded)
        assertEquals(90_000L, report.heldBytes)
        assertArrayEquals(plain["obj-2"], vaultBytes("obj-2"))
        assertFalse(vault.fileForSourceObjectId("obj-1").exists())
    }

    @Test fun anotherDevicesPlanOrAnIncompletePlanCannotClearTheVault() {
        plan = listOf("m1" to "i1")
        engine().run("phone-1")
        val row = JSONObject().put("media_file_id", "m2").put("item_id", "i2").put("title", "Title m2").put("size_bytes", 90_000)
        for (response in listOf(
            JSONObject().put("device_id", "other").put("total_bytes", 0).put("files", JSONArray()),
            JSONObject().put("device_id", "phone-1").put("total_bytes", 0),
            JSONObject().put("device_id", "phone-1").put("total_bytes", 0).put("files", JSONArray().put(JSONObject().put("media_file_id", "m2"))),
            JSONObject().put("device_id", "phone-1").put("total_bytes", 90_000).put("files", JSONArray()),
            JSONObject().put("device_id", "phone-1").put("total_bytes", 180_000).put("files", JSONArray().put(row).put(row)),
        )) {
            planOverride = response
            assertThrows(TransientSyncException::class.java) { engine().run("phone-1") }
            assertEquals(1, reports.size)
            assertEquals("m1", manifest.list().single().mediaFileId)
            assertArrayEquals(plain["obj-1"], vaultBytes("obj-1"))
        }
    }

    @Test fun droppingOneReferenceKeepsTheSharedVaultCopy() {
        plan = listOf("m1" to "i1")
        engine().run("phone-1")
        manifest.put(ManifestEntry("another-library", "obj-1", 200_000))
        val report = engine().run("phone-1")
        assertEquals(listOf("another-library"), report.removed)
        assertTrue(report.downloaded.isEmpty())
        assertArrayEquals(plain["obj-1"], vaultBytes("obj-1"))
    }

    @Test fun aRevokedDownloadNeverFallsBackToPlayback() {
        plan = listOf("m1" to "i1")
        allowDownload = false
        val report = engine().run("phone-1")
        assertEquals("Download revoked", report.failed.single().error)
        assertFalse(report.retry)
        assertTrue(requests.none { it.path.startsWith("/s3/") || it.path.startsWith("/api/v1/playback/") })
        assertTrue(manifest.list().isEmpty())
        assertEquals(0, reports.single().length())
    }

    @Test fun removesWhatThePlanDroppedBeforeDownloading() {
        engine().run("phone-1")
        plan = listOf("m2" to "i2")
        val report = engine().run("phone-1")
        assertEquals(listOf("m1"), report.removed)
        assertFalse(vault.fileForSourceObjectId("obj-1").exists())
        assertTrue(vault.fileForSourceObjectId("obj-2").exists())
        assertEquals(listOf("m2"), manifest.list().map { it.mediaFileId })
        assertEquals(1, reports.last().length())
    }

    @Test fun anInterruptedDownloadResumesWhereItStopped() {
        plan = listOf("m1" to "i1")
        synchronized(cutAt) { cutAt["obj-1"] = 100_000 }
        val first = engine().run("phone-1")
        assertTrue("a cut connection is worth a retry", first.retry)
        assertTrue(first.downloaded.isEmpty())
        val partial = tmp.root.resolve("partial/obj-1.bin.enc.part")
        assertEquals(100_000L, partial.length())
        assertFalse(vault.fileForSourceObjectId("obj-1").exists())

        val second = engine().run("phone-1")
        assertEquals(listOf("m1"), second.downloaded)
        assertEquals("bytes=100000-", requests.last { it.path.startsWith("/s3/obj-1") }.headers["range"])
        assertArrayEquals(plain["obj-1"], vaultBytes("obj-1"))
        assertFalse("the ciphertext is gone once decrypted", partial.exists())
    }

    @Test fun stopsWhenAskedAndStillReports() {
        var calls = 0
        val report = engine().run("phone-1", shouldStop = { calls++ > 0 && manifest.list().isNotEmpty() })
        assertEquals("stopped", report.stoppedReason)
        assertEquals(listOf("m1"), report.downloaded)
        assertEquals(1, reports.last().length())
    }

    @Test fun skipsFilesThatDontFitOnTheDevice() {
        val report = engine(free = 1_000).run("phone-1")
        assertTrue(report.downloaded.isEmpty())
        assertTrue(report.failed.filter { it.mediaFileId != "m3" }.all { it.error.startsWith("Not enough space") })
        assertTrue(requests.none { it.path.startsWith("/s3/") })
    }

    @Test fun anUnreachablePlanIsRetriedLater() {
        planStatus = 503
        try {
            engine().run("phone-1")
            throw AssertionError("expected a retry")
        } catch (_: TransientSyncException) {
        }
        val signedOut = OfflineSyncEngine({ null }, vault, manifest, tmp.root.resolve("partial")).run("phone-1")
        assertEquals("not signed in", signedOut.stoppedReason)
    }

    @Test fun adoptsTheWebLayersManifestOnlyForFilesThatExist() {
        vault.directory.mkdirs()
        vault.fileForSourceObjectId("obj-9").writeBytes(ByteArray(3))
        manifest.adopt(listOf(ManifestEntry("m9", "obj-9", 3), ManifestEntry("m8", "obj-8", 3), ManifestEntry("m7", "obj-9", 4)), vault::contains)
        assertEquals(listOf("m9"), manifest.list().map { it.mediaFileId })
        val s = OfflineSyncSettings(true, "phone-1", wifiOnly = false, chargingOnly = true)
        assertEquals(s, OfflineSyncSettings.fromJson(s.toJson()))
        assertNull(OfflineSyncSettings.fromJson("nope"))
    }

    @Test fun theScheduleFollowsTheSettings() {
        assertNull("off means no job", OfflineSyncSchedule.of(OfflineSyncSettings(false, "phone-1")))
        val wifi = OfflineSyncSchedule.of(OfflineSyncSettings(true, "phone-1"))!!
        assertTrue(wifi.unmeteredOnly)
        assertFalse(wifi.chargingOnly)
        assertTrue(wifi.storageNotLow)
        assertEquals(360L, wifi.intervalMinutes)
        val any = OfflineSyncSchedule.of(OfflineSyncSettings(true, "phone-1", wifiOnly = false, chargingOnly = true))!!
        assertFalse(any.unmeteredOnly)
        assertTrue(any.chargingOnly)
    }
}
