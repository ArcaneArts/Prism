package art.arcane.prism.mobilenative

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.net.HttpURLConnection
import java.net.Socket
import java.net.URL
import java.util.UUID

class UploadOutboxTest {
    @get:Rule val folder = TemporaryFolder()

    private fun upload(size: Long) =
        OutgoingUpload(UUID.randomUUID().toString(), "http://worker", "me", "Song.flac", size, 1000, directS3 = false)

    private fun put(url: String, body: ByteArray): Int {
        val connection = URL(url).openConnection() as HttpURLConnection
        connection.requestMethod = "PUT"
        connection.doOutput = true
        connection.setFixedLengthStreamingMode(body.size)
        connection.outputStream.use { it.write(body) }
        return connection.responseCode
    }

    @Test fun thePageHandsAFileOverOnce() {
        val outbox = UploadOutbox(File(folder.root, "outbox"))
        val server = LoopbackDecryptServer()
        server.start()
        try {
            val body = patternPlaintext(3_000_000)
            val item = upload(body.size.toLong())
            val url = server.receive(outbox.incoming(item), item.size) { outbox.add(item) }
            assertTrue("nothing to send before the file is here", outbox.list().isEmpty())
            assertEquals(204, put(url, body))
            assertEquals(listOf(item), outbox.list())
            assertArrayEquals(body, outbox.file(item.uploadId).readBytes())
            assertEquals("the address works once", 404, put(url, body))

            val short = upload(10)
            assertEquals(400, put(server.receive(outbox.incoming(short), short.size) { throw AssertionError("wrong size") }, ByteArray(9)))
            val empty = upload(0)
            assertEquals(204, put(server.receive(outbox.incoming(empty), 0) { outbox.add(empty) }, ByteArray(0)))
            outbox.remove(item.uploadId.uppercase())
            assertEquals(listOf(empty), outbox.list())
            assertFalse(outbox.file(item.uploadId).exists())
        } finally {
            server.stop()
        }
    }

    @Test fun waitsForItsOwnLoginAndKeepsARefusalUntilItIsRetried() {
        val outbox = UploadOutbox(folder.root)
        val item = upload(2500)
        outbox.incoming(item).writeBytes(ByteArray(2500))
        outbox.add(item)
        for (other in listOf(null, CarSession(item.baseUrl, "t", null, "someone else"))) {
            assertTrue(UploadEngine(outbox, { other }).run())
            assertEquals(listOf(item), outbox.list())
        }
        outbox.file(item.uploadId).delete()
        assertFalse(UploadEngine(outbox, { null }).run())
        assertEquals("This file is gone from the device. Add it again.", outbox.list().single().refusal)
        outbox.retry(item.uploadId)
        assertNull(outbox.list().single().refusal)

        val half = outbox.incoming(upload(5)).apply { writeBytes(ByteArray(2)) }
        outbox.sweep()
        assertFalse(half.exists())
        assertEquals(1, outbox.list().size)
        outbox.sweep(System.currentTimeMillis() + 49 * 3_600_000L)
        assertTrue(outbox.list().isEmpty())
    }

    /** `tests/e2e/run_phase7_uploads_e2e.py` reserves these on a real worker and checks what arrived. */
    @Test fun sendsFilesInPiecesAcrossRestarts() {
        val env = System.getenv()
        assumeNotNull(env["PRISM_LIVE_UPLOADS"], env["PRISM_LIVE_DIR"])
        val directory = File(env.getValue("PRISM_LIVE_DIR"))
        val plan = JSONObject(File(env.getValue("PRISM_LIVE_UPLOADS")).readText())
        val worker = plan.getString("worker")
        val session = CarSession(worker, plan.getString("token"), null, "me")
        val uploads = plan.getJSONArray("uploads")
        for (index in 0 until uploads.length()) {
            val item = uploads.getJSONObject(index)
            val upload = OutgoingUpload.fromJson(JSONObject(item.toString()).put("baseUrl", worker).put("linkKey", "me"))
            val outbox = UploadOutbox(directory)
            File(item.getString("path")).copyTo(outbox.incoming(upload))
            outbox.add(upload)
        }
        // The app is closed after every part, so every run starts from what the disk remembers.
        var runs = 0
        do {
            runs += 1
            assertTrue(runs < 200)
            var parts = 0
            val again = UploadEngine(UploadOutbox(directory), { session }, Desktop).run({ parts > 0 }) { parts += 1 }
        } while (again)
        val left = UploadOutbox(directory).list()
        assertEquals(left.map { null }, left.map { it.refusal })
        assertTrue(left.size == uploads.length() && left.all { it.finished })
        assertTrue("no upload took more than one part", runs > uploads.length())
    }
}

/** Android's HttpURLConnection sends PATCH. The desktop Java that runs these tests doesn't. */
private val Desktop = UploadTransport { method, url, headers, body ->
    val target = URL(url)
    Socket(target.host, target.port).use { socket ->
        val bytes = body ?: ByteArray(0)
        val head = StringBuilder("$method ${target.file} HTTP/1.1\r\nHost: ${target.host}:${target.port}\r\nConnection: close\r\n")
        headers.forEach { (name, value) -> head.append("$name: $value\r\n") }
        if (body != null) head.append("Content-Length: ${bytes.size}\r\n")
        socket.getOutputStream().apply {
            write("$head\r\n".toByteArray(Charsets.ISO_8859_1))
            write(bytes)
            flush()
        }
        val answer = ByteArrayOutputStream().also { socket.getInputStream().copyTo(it) }.toString("ISO-8859-1")
        val lines = answer.substringBefore("\r\n\r\n").split("\r\n")
        val names = lines.drop(1).associate { it.substringBefore(':').lowercase() to it.substringAfter(':').trim() }
        UploadResponse(lines[0].split(' ')[1].toInt(), answer.substringAfter("\r\n\r\n").toByteArray(Charsets.ISO_8859_1)) { names[it.lowercase()] }
    }
}
