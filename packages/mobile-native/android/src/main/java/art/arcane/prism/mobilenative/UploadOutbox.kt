package art.arcane.prism.mobilenative

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID

/**
 * Uploads that go on without the web page. The page reserves an upload with the worker and hands the
 * file over ([LoopbackDecryptServer.receive]). [UploadEngine] then sends the parts and finishes it,
 * also in the background and after the app was closed.
 */
data class OutgoingUpload(
    val uploadId: String,
    val baseUrl: String,
    /** The login and profile that reserved it. No other session may send it. */
    val linkKey: String,
    val name: String,
    val size: Long,
    val partBytes: Long,
    /** Parts go to storage with signed links. Otherwise the worker takes them in order. */
    val directS3: Boolean,
    /** Seals the file for encrypted storage. */
    val sealing: Sealing? = null,
    val etags: List<String> = emptyList(),
    val sent: Long = 0,
    val finished: Boolean = false,
    /** Why it was refused. It stays until someone retries or removes it. */
    val refusal: String? = null,
) {
    data class Sealing(val key: String, val salt: String, val chunkSize: Int)

    init {
        UUID.fromString(uploadId)
        require(partBytes > 0 && size >= 0) { "invalid upload" }
    }

    /** Bytes that go over the network. */
    val total: Long get() = sealing?.let { PrismCrypt.ciphertextSizeForPlaintext(size, it.chunkSize) } ?: size

    fun toJson(): JSONObject = JSONObject()
        .put("uploadId", uploadId).put("baseUrl", baseUrl).put("linkKey", linkKey).put("name", name)
        .put("size", size).put("partBytes", partBytes).put("directS3", directS3)
        .put("sealing", sealing?.let { JSONObject().put("key", it.key).put("salt", it.salt).put("chunkSize", it.chunkSize) })
        .put("etags", JSONArray(etags)).put("sent", sent).put("finished", finished).put("refusal", refusal)

    companion object {
        fun fromJson(json: JSONObject): OutgoingUpload {
            val etags = json.optJSONArray("etags") ?: JSONArray()
            return OutgoingUpload(
                json.getString("uploadId"), json.getString("baseUrl"), json.getString("linkKey"), json.getString("name"),
                json.getLong("size"), json.getLong("partBytes"), json.getBoolean("directS3"),
                json.optJSONObject("sealing")?.let { Sealing(it.getString("key"), it.getString("salt"), it.getInt("chunkSize")) },
                List(etags.length(), etags::getString), json.optLong("sent"), json.optBoolean("finished"),
                if (json.isNull("refusal")) null else json.getString("refusal"),
            )
        }
    }
}

/** The files waiting to be sent and how far each one got, in a folder of their own. */
class UploadOutbox(private val directory: File) {
    fun list(): List<OutgoingUpload> = synchronized(lock) {
        directory.listFiles { file -> file.name.endsWith(".json") }.orEmpty().sortedBy { it.name }
            .mapNotNull { runCatching { OutgoingUpload.fromJson(JSONObject(it.readText())) }.getOrNull() }
    }

    fun file(uploadId: String) = File(directory, "${uploadId.lowercase()}.bin")

    private fun record(uploadId: String) = File(directory, "${uploadId.lowercase()}.json")

    /** Where the page's copy of the file arrives. [add] makes it an upload. */
    fun incoming(upload: OutgoingUpload): File {
        directory.mkdirs()
        return File(directory, "${upload.uploadId.lowercase()}.part")
    }

    /** The whole file has arrived. */
    fun add(upload: OutgoingUpload): Unit = synchronized(lock) {
        val target = file(upload.uploadId)
        target.delete()
        if (!incoming(upload).renameTo(target)) throw IOException("couldn't keep the file")
        write(upload)
    }

    /** Saves progress. False if the upload was removed meanwhile. */
    fun update(upload: OutgoingUpload): Boolean = synchronized(lock) {
        record(upload.uploadId).exists().also { if (it) write(upload) }
    }

    fun retry(uploadId: String) {
        list().find { it.uploadId.equals(uploadId, ignoreCase = true) }?.let { update(it.copy(refusal = null)) }
    }

    fun remove(uploadId: String): Unit = synchronized(lock) {
        record(uploadId).delete()
        file(uploadId).delete()
        File(directory, "${uploadId.lowercase()}.part").delete()
    }

    /**
     * Call when the app starts: drops files the page never finished handing over, and uploads
     * without progress for two days. The worker gives those up after one.
     */
    fun sweep(now: Long = System.currentTimeMillis()) {
        directory.listFiles { file -> file.name.endsWith(".part") }?.forEach { it.delete() }
        list().filter { now - record(it.uploadId).lastModified() > 2 * 24 * 3_600_000L }.forEach { remove(it.uploadId) }
    }

    fun wipe(): Unit = synchronized(lock) { directory.deleteRecursively() }

    private fun write(upload: OutgoingUpload) {
        val next = File(directory, "${upload.uploadId.lowercase()}.next")
        next.writeText(upload.toJson().toString())
        if (!next.renameTo(record(upload.uploadId))) throw IOException("couldn't save the upload")
    }

    private companion object {
        /** The app and its background job share the folder. */
        val lock = Any()
    }
}

/** One HTTP answer, however it was fetched. */
class UploadResponse(val status: Int, val body: ByteArray, private val headers: (String) -> String?) {
    fun header(name: String): String? = headers(name)
}

fun interface UploadTransport {
    /** Throws [IOException] if no answer came. */
    fun send(method: String, url: String, headers: Map<String, String>, body: ByteArray?): UploadResponse
}

private val network = UploadTransport { method, url, headers, body ->
    val connection = URL(url).openConnection() as HttpURLConnection
    try {
        connection.requestMethod = method
        connection.connectTimeout = 30_000
        // Finishing a large file can take the worker minutes.
        connection.readTimeout = if (method == "POST") 600_000 else 120_000
        connection.useCaches = false
        connection.instanceFollowRedirects = false
        headers.forEach(connection::setRequestProperty)
        if (body != null) {
            connection.doOutput = true
            connection.setFixedLengthStreamingMode(body.size)
            connection.outputStream.use { it.write(body) }
        }
        val status = connection.responseCode
        val answer = (if (status >= 400) connection.errorStream else connection.inputStream)?.use { it.readBytes() }
        val names = connection.headerFields.entries.mapNotNull { (name, values) -> name?.lowercase()?.let { it to values.last() } }.toMap()
        UploadResponse(status, answer ?: ByteArray(0)) { names[it.lowercase()] }
    } finally {
        connection.disconnect()
    }
}

/** Sends what the outbox holds, one file after the other. */
class UploadEngine(
    private val outbox: UploadOutbox,
    private val session: () -> CarSession?,
    private val transport: UploadTransport = network,
) {
    private class Refused(message: String) : Exception(message)
    private class Removed : Exception()
    private class Stopped : Exception()

    /**
     * True if something is left that only needs a connection, the right login or more time.
     * [shouldStop] is asked before every request. [onChange] hears about every part and result.
     */
    fun run(shouldStop: () -> Boolean = { false }, onChange: (OutgoingUpload) -> Unit = {}): Boolean {
        var again = false
        for (upload in outbox.list().filter { !it.finished && it.refusal == null }) {
            var current = upload
            fun save(next: OutgoingUpload) {
                current = next
                if (!outbox.update(next)) throw Removed()
                onChange(next)
            }
            try {
                send({ current }, ::save, shouldStop)
                outbox.file(upload.uploadId).delete()
                save(current.copy(finished = true))
            } catch (_: Removed) {
                continue
            } catch (_: Stopped) {
                return true
            } catch (refused: Refused) {
                val next = current.copy(refusal = refused.message)
                if (outbox.update(next)) onChange(next)
            } catch (_: IOException) {
                again = true
            }
        }
        return again
    }

    private fun send(state: () -> OutgoingUpload, save: (OutgoingUpload) -> Unit, shouldStop: () -> Boolean) {
        val upload = state()
        val source = outbox.file(upload.uploadId)
        if (!source.isFile) throw Refused("This file is gone from the device. Add it again.")
        val total = upload.total
        RandomAccessFile(source, "r").use { file ->
            if (upload.directS3) {
                // Storage takes an empty file as one empty part.
                val count = maxOf(1, (total + upload.partBytes - 1) / upload.partBytes)
                while (state().etags.size < count) {
                    if (shouldStop()) throw Stopped()
                    val number = state().etags.size + 1
                    val start = (number - 1) * upload.partBytes
                    val end = minOf(total, start + upload.partBytes)
                    val etag = store(bytes(upload, file, start, end), number, upload)
                    save(state().copy(etags = state().etags + etag, sent = end))
                }
            } else if (upload.sent < total || total == 0L) {
                // The worker knows what arrived, also when its last answer got lost.
                var sent = offset(call(upload, "HEAD", "")) ?: throw TransientSyncException("Prism returned no offset")
                while (sent < total) {
                    if (shouldStop()) throw Stopped()
                    val part = bytes(upload, file, sent, minOf(total, sent + upload.partBytes))
                    val answer = call(upload, "PATCH", "", part, mapOf("Upload-Offset" to "$sent", "Content-Type" to "application/octet-stream"))
                    sent = offset(answer)?.takeIf { it > sent } ?: throw TransientSyncException("Prism didn't confirm the part")
                    save(state().copy(sent = sent))
                }
            }
        }
        if (shouldStop()) throw Stopped()
        val parts = JSONArray()
        state().etags.forEachIndexed { index, etag -> parts.put(JSONObject().put("part_number", index + 1).put("etag", etag)) }
        val body = JSONObject().put("parts", parts).put("expected_blake3", JSONObject.NULL)
        // Prism answers a repeated request the same way, so a lost answer does no harm.
        call(upload, "POST", "/complete", body.toString().toByteArray(), mapOf("Content-Type" to "application/json"))
    }

    /** The bytes `[start, end)` that go over the network, sealed if the storage is encrypted. */
    private fun bytes(upload: OutgoingUpload, file: RandomAccessFile, start: Long, end: Long): ByteArray {
        fun plain(from: Long, to: Long): ByteArray {
            val out = ByteArray(Math.toIntExact(maxOf(0, to - from)))
            file.seek(from)
            try {
                file.readFully(out)
            } catch (_: java.io.EOFException) {
                throw Refused("This file changed or can't be read anymore. Add it again.")
            }
            return out
        }
        val sealing = upload.sealing ?: return plain(start, end)
        val key = PrismCrypt.FileKey.fromBase64(sealing.key, sealing.salt, sealing.chunkSize)
        val header = key.header()
        val head = PrismCrypt.HEADER_LEN.toLong()
        val chunk = sealing.chunkSize.toLong()
        val sealed = chunk + PrismCrypt.TAG_LEN
        val out = ByteArray(Math.toIntExact(end - start))
        var at = start
        while (at < end) {
            val piece: ByteArray
            val offset: Long
            if (at < head) {
                piece = header.raw
                offset = at
            } else {
                val index = (at - head) / sealed
                val from = index * chunk
                piece = PrismCrypt.encryptChunk(key, header, index, from + chunk >= upload.size, plain(from, minOf(upload.size, from + chunk)))
                offset = at - head - index * sealed
            }
            val length = minOf(piece.size - offset, end - at).toInt()
            piece.copyInto(out, (at - start).toInt(), offset.toInt(), offset.toInt() + length)
            at += length
        }
        return out
    }

    private fun store(part: ByteArray, number: Int, upload: OutgoingUpload): String {
        // A link can run out before it is used.
        for (attempt in 0..1) {
            val url = JSONObject(String(call(upload, "GET", "/parts/$number/presign").body)).getString("url")
            val answer = transport.send("PUT", url, emptyMap(), part)
            val body = String(answer.body)
            when {
                answer.status in 200..299 -> return answer.header("ETag")?.replace("\"", "") ?: throw Refused("Storage didn't return a receipt.")
                answer.status == 403 && attempt == 0 -> continue
                answer.status == 400 && "RequestTimeout" in body || answer.status == 408 || answer.status == 429 || answer.status >= 500 ->
                    throw TransientSyncException("storage answered ${answer.status}")
                else -> throw Refused("Storage refused part $number (${answer.status}).")
            }
        }
        throw Refused("Storage refused part $number (403).")
    }

    private fun offset(answer: UploadResponse): Long? = answer.header("Upload-Offset")?.toLongOrNull()

    private fun call(
        upload: OutgoingUpload, method: String, path: String, body: ByteArray? = null, headers: Map<String, String> = emptyMap(),
    ): UploadResponse {
        val session = session()?.takeIf { it.baseUrl.trimEnd('/') == upload.baseUrl.trimEnd('/') && it.linkKey == upload.linkKey }
            ?: throw TransientSyncException("Another login is active")
        val url = "${upload.baseUrl.trimEnd('/')}/api/v1/uploads/${upload.uploadId}$path"
        val answer = transport.send(method, url, headers + ("Authorization" to "Bearer ${session.accessToken}"), body)
        val status = answer.status
        return when {
            status in 200..299 -> answer
            status == 507 -> throw Refused("The destination is full. Free some space, then retry.")
            // After a lost answer the worker expects another part. The next run asks where to go on.
            status == 401 || status == 408 || status == 429 || status >= 500 || (status == 409 && method == "PATCH") ->
                throw TransientSyncException("Prism answered $status")
            else -> {
                val message = runCatching { JSONObject(String(answer.body)).getString("message") }.getOrNull()
                throw Refused(message ?: "Prism refused the upload ($status).")
            }
        }
    }
}
