package art.arcane.prism.mobilenative

import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketException
import java.net.URL
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/** Produces plaintext bytes `[start, endExclusive)` of a media object. */
fun interface PlaintextRangeReader {
    fun read(start: Long, endExclusive: Long): ByteArray
}

class SignedS3Url(val url: String, val expiresAtMs: Long? = null)

class S3PlaybackLink(
    initial: SignedS3Url,
    private val clock: () -> Long = System::currentTimeMillis,
    private val renew: (() -> SignedS3Url)? = null,
) {
    private var current = initial

    @Synchronized
    fun url(rejected: String? = null): String {
        val refresh = renew ?: return current.url
        val stale = if (rejected != null) rejected == current.url else current.expiresAtMs?.let { it <= clock() + 2_000 } == true
        if (stale) current = refresh()
        return current.url
    }

    internal fun <Result : Any> fetch(read: (String) -> Result?): Result {
        val original = url()
        read(original)?.let { return it }
        val replacement = url(rejected = original)
        if (replacement == original) throw PrismCryptException("Storage refused the playback link")
        return read(replacement) ?: throw PrismCryptException("Storage refused the renewed playback link")
    }
}

internal class RawS3RangeReader(
    private val link: S3PlaybackLink,
    private val timeoutMs: Int,
    private val active: () -> Boolean,
) : PlaintextRangeReader {
    private data class ObjectInfo(val size: Long, val etag: String?)

    private val original = range(0, 1, null).first
    val size: Long get() = original.size

    override fun read(start: Long, endExclusive: Long): ByteArray {
        if (start == endExclusive) return byteArrayOf()
        require(start >= 0 && endExclusive in (start + 1)..size)
        return range(start, endExclusive, original).second
    }

    private fun range(start: Long, endExclusive: Long, expected: ObjectInfo?) = link.fetch { url ->
        if (!active()) throw CarBrowseException.NotSignedIn()
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.connectTimeout = timeoutMs
            connection.readTimeout = timeoutMs
            connection.useCaches = false
            connection.instanceFollowRedirects = false
            connection.setRequestProperty("Range", "bytes=$start-${endExclusive - 1}")
            connection.setRequestProperty("Accept-Encoding", "identity")
            val status = connection.responseCode
            if (status == 401 || status == 403) return@fetch null
            val header = connection.getHeaderField("Content-Range")
            val total = header?.substringAfterLast('/')?.toLongOrNull()
            if (status != 206 || total == null || total < endExclusive || header != "bytes $start-${endExclusive - 1}/$total") {
                throw CarPlaybackException("Storage did not return the requested audio range (HTTP $status).")
            }
            val info = ObjectInfo(total, connection.getHeaderField("ETag"))
            if (expected != null && info != expected) throw CarPlaybackException("The audio file changed. Reopen the track.")
            val bytes = ByteArray(Math.toIntExact(endExclusive - start))
            DataInputStream(connection.inputStream).use { input ->
                input.readFully(bytes)
                if (input.read() != -1) throw CarPlaybackException("Storage returned too much audio.")
            }
            if (!active()) throw CarBrowseException.NotSignedIn()
            info to bytes
        } finally {
            connection.disconnect()
        }
    }
}

/** Fetches only the chunk-aligned ciphertext from an S3 presigned URL and decrypts it with `javax.crypto`. */
class EncryptedS3RangeReader(
    private val link: S3PlaybackLink,
    private val params: DecryptionParams,
    private val connectTimeoutMs: Int = 15_000,
    private val readTimeoutMs: Int = 30_000,
) : PlaintextRangeReader {
    private val fileKey = params.fileKey()
    private val header = fileKey.header()

    override fun read(start: Long, endExclusive: Long): ByteArray {
        val plan = PrismCrypt.planRange(start, endExclusive, params.chunkSize, params.ciphertextSize)
        if (plan.expectedPlaintextLength == 0) return ByteArray(0)
        val ciphertext = link.fetch { url -> fetch(url, plan) }
        return PrismCrypt.decryptRange(fileKey, header, plan, ciphertext)
    }

    private fun fetch(url: String, plan: PrismCrypt.RangePlan): ByteArray? {
        val conn = URL(url).openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = connectTimeoutMs
            conn.readTimeout = readTimeoutMs
            conn.useCaches = false
            val offsets = "${plan.ciphertextStart}-${plan.ciphertextEnd - 1}"
            conn.setRequestProperty("Range", "bytes=$offsets")
            conn.setRequestProperty("Accept-Encoding", "identity")
            val status = conn.responseCode
            if (status == 401 || status == 403) return null
            val size = params.ciphertextSize
            val length = when {
                status == 206 && conn.getHeaderField("Content-Range") == "bytes $offsets/$size" ->
                    plan.ciphertextEnd - plan.ciphertextStart
                // Keep the small-file fallback, but never skip through a movie to seek.
                status == 200 && size <= 1_048_576 -> size
                else -> throw PrismCryptException("Storage did not return the requested range (HTTP $status)")
            }
            val declared = conn.getHeaderField("Content-Length")?.toLongOrNull()
            if (declared != null && declared != length) throw PrismCryptException("Incorrect storage response length")
            val body = ByteArray(Math.toIntExact(length))
            DataInputStream(conn.inputStream).use { input ->
                input.readFully(body)
                if (input.read() != -1) throw PrismCryptException("Storage returned too much data")
            }
            return if (status == 206) body
            else body.copyOfRange(plan.ciphertextStart.toInt(), plan.ciphertextEnd.toInt())
        } finally {
            conn.disconnect()
        }
    }
}

/** Serves slices of an already-decrypted offline vault file. */
class PlaintextFileReader(private val file: File) : PlaintextRangeReader {
    override fun read(start: Long, endExclusive: Long): ByteArray {
        RandomAccessFile(file, "r").use { raf ->
            val buf = ByteArray((endExclusive - start).toInt())
            raf.seek(start)
            raf.readFully(buf)
            return buf
        }
    }
}

/**
 * `127.0.0.1:<ephemeral>` HTTP/1.1 server that turns encrypted S3 objects into seekable plaintext URLs
 * for the WebView's `<audio>` / `<video>` / pdf.js and ExoPlayer (RFC 9110 `Range` → `206`).
 * Responses are streamed window-by-window so a `bytes=0-` request never buffers the whole file.
 */
class LoopbackDecryptServer(
    private val windowChunks: Long = 16,
    private val vaultLookup: (DecryptionParams) -> File? = { null },
) {
    /** One URL's bytes: how to read them, how many there are and the window size to read in. */
    private class Registration(
        val reader: () -> PlaintextRangeReader,
        val size: Long,
        val chunkSize: Long,
        contentType: String,
    ) {
        val contentType = contentType.takeIf { it.isNotBlank() && it.all { char -> char in ' '..'~' } }
            ?: "application/octet-stream"
    }

    private class Request(val method: String, val path: String, val headers: Map<String, String>)

    /** One file the page may send here, once. */
    private class Receiver(val file: File, val size: Long, val done: () -> Unit)

    private val registrations = ConcurrentHashMap<String, Registration>()
    private val receivers = ConcurrentHashMap<String, Receiver>()
    private val random = SecureRandom()
    @Volatile private var server: ServerSocket? = null
    private var acceptThread: Thread? = null
    private var workers: ExecutorService? = null

    val port: Int get() = server?.localPort ?: 0

    @Synchronized
    fun start(): Int {
        server?.let { if (!it.isClosed) return it.localPort }
        val socket = ServerSocket()
        socket.reuseAddress = true
        socket.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0), 64)
        val pool = Executors.newCachedThreadPool { r -> Thread(r, "prism-loopback-conn").apply { isDaemon = true } }
        server = socket
        workers = pool
        acceptThread = Thread({
            while (!socket.isClosed) {
                val client = try { socket.accept() } catch (_: SocketException) { break }
                pool.execute { handle(client) }
            }
        }, "prism-loopback-accept").apply { isDaemon = true; start() }
        return socket.localPort
    }

    @Synchronized
    fun stop() {
        server?.close()
        server = null
        workers?.shutdownNow()
        workers = null
        acceptThread = null
        registrations.clear()
        receivers.clear()
    }

    /** Registers an encrypted S3 object and returns `http://127.0.0.1:<port>/stream/<token>`. */
    fun register(presignedUrl: String, params: DecryptionParams, contentType: String): String =
        register(S3PlaybackLink(SignedS3Url(presignedUrl)), params, contentType)

    fun register(link: S3PlaybackLink, params: DecryptionParams, contentType: String): String {
        val remote = EncryptedS3RangeReader(link, params)
        return add(
            Registration(
                reader = { vaultLookup(params)?.let { PlaintextFileReader(it) } ?: remote },
                size = params.plaintextSize,
                chunkSize = params.chunkSize.toLong(),
                contentType = contentType,
            ),
        )
    }

    /** Registers any byte source (a worker stream read with a fresh token per range, say). */
    fun registerReader(reader: PlaintextRangeReader, size: Long, contentType: String, windowBytes: Long = 1L shl 20): String =
        add(Registration({ reader }, size, windowBytes, contentType))

    /**
     * Returns a URL that takes one `PUT` of exactly [size] bytes, writes it to [file] and calls [done].
     * The page can hand over a file of any size this way without holding it in memory.
     */
    fun receive(file: File, size: Long, done: () -> Unit): String = url("upload") { receivers[it] = Receiver(file, size, done) }

    fun unregister(url: String) {
        val prefix = "http://127.0.0.1:$port/stream/"
        if (url.startsWith(prefix)) registrations.remove(url.removePrefix(prefix))
    }

    private fun add(reg: Registration): String = url("stream") { registrations[it] = reg }

    private fun url(kind: String, register: (String) -> Unit): String {
        val p = port
        if (p == 0) throw PrismCryptException("loopback server is not running")
        val raw = ByteArray(16).also { random.nextBytes(it) }
        val token = raw.joinToString("") { "%02x".format(it) }
        register(token)
        return "http://127.0.0.1:$p/$kind/$token"
    }

    internal fun windowEnd(pos: Long, end: Long, chunkSize: Long): Long =
        minOf(end, (pos / chunkSize + windowChunks) * chunkSize - 1)

    private fun handle(socket: Socket) {
        socket.use { s ->
            try {
                s.soTimeout = 30_000
                val input = BufferedInputStream(s.getInputStream())
                val req = readRequest(input) ?: return
                if (req.method == "PUT") take(req, input, s.getOutputStream()) else route(req, s.getOutputStream())
            } catch (_: Exception) {
                // Client went away or upstream failed mid-body: closing the socket is all we can do.
            }
        }
    }

    private fun take(req: Request, input: InputStream, out: OutputStream) {
        val parts = req.path.substringBefore('?').split('/').filter { it.isNotEmpty() }
        val receiver = parts.takeIf { it.size == 2 && it[0] == "upload" }?.let { receivers.remove(it[1]) }
            ?: return writeText(out, 404, "Not Found", "unknown upload token")
        if (req.headers["content-length"]?.toLongOrNull() != receiver.size) {
            return writeText(out, 400, "Bad Request", "unexpected size")
        }
        try {
            receiver.file.outputStream().use { file ->
                val buffer = ByteArray(256 * 1024)
                var left = receiver.size
                while (left > 0) {
                    val read = input.read(buffer, 0, minOf(left, buffer.size.toLong()).toInt())
                    if (read < 0) throw EOFException("the page stopped sending")
                    file.write(buffer, 0, read)
                    left -= read
                }
            }
            receiver.done()
        } catch (e: Exception) {
            receiver.file.delete()
            return writeText(out, 507, "Insufficient Storage", "couldn't keep the file: ${e.message}")
        }
        writeHead(out, 204, "No Content", emptyMap())
    }

    private fun route(req: Request, out: OutputStream) {
        if (req.method == "OPTIONS") {
            writeHead(out, 204, "No Content", emptyMap())
            return
        }
        if (req.method != "GET" && req.method != "HEAD") {
            writeText(out, 405, "Method Not Allowed", "method not allowed")
            return
        }
        val parts = req.path.substringBefore('?').split('/').filter { it.isNotEmpty() }
        if (parts.size != 2 || parts[0] != "stream") {
            writeText(out, 404, "Not Found", "not found")
            return
        }
        val token = parts[1]
        val reg = registrations[token] ?: run {
            writeText(out, 404, "Not Found", "unknown loopback stream token")
            return
        }
        val total = reg.size
        when (val range = ByteRange.parse(req.headers["range"], total)) {
            is ByteRange.NotSatisfiable -> writeHead(
                out, 416, "Range Not Satisfiable",
                mapOf("Content-Range" to "bytes */$total", "Content-Length" to "0"),
            )
            is ByteRange.Empty -> writeHead(
                out, 200, "OK",
                mapOf("Content-Type" to reg.contentType, "Content-Length" to "0", "Accept-Ranges" to "bytes"),
            )
            is ByteRange.Satisfiable -> {
                val reader = reg.reader()
                val chunk = reg.chunkSize
                // Decrypt the first window before committing to a 2xx status, so failures surface as 502.
                val firstEnd = windowEnd(range.start, range.end, chunk)
                val firstWindow = try {
                    reader.read(range.start, firstEnd + 1)
                } catch (_: Exception) {
                    writeText(out, 502, "Bad Gateway", "loopback read failed")
                    return
                }
                if (registrations[token] !== reg) {
                    writeText(out, 404, "Not Found", "unknown loopback stream token")
                    return
                }
                val headers = linkedMapOf(
                    "Content-Type" to reg.contentType,
                    "Content-Length" to (range.end - range.start + 1).toString(),
                    "Accept-Ranges" to "bytes",
                )
                if (range.partial) headers["Content-Range"] = "bytes ${range.start}-${range.end}/$total"
                writeHead(out, if (range.partial) 206 else 200, if (range.partial) "Partial Content" else "OK", headers)
                if (req.method == "HEAD") return
                out.write(firstWindow)
                var pos = firstEnd + 1
                while (pos <= range.end) {
                    if (registrations[token] !== reg) return
                    val wEnd = windowEnd(pos, range.end, chunk)
                    val bytes = reader.read(pos, wEnd + 1)
                    if (registrations[token] !== reg) return
                    out.write(bytes)
                    pos = wEnd + 1
                }
                out.flush()
            }
        }
    }

    private fun readRequest(ins: InputStream): Request? {
        val head = ByteArrayOutputStream()
        var matched = 0
        val terminator = byteArrayOf('\r'.code.toByte(), '\n'.code.toByte(), '\r'.code.toByte(), '\n'.code.toByte())
        while (matched < 4) {
            val b = ins.read()
            if (b < 0 || head.size() > 32 * 1024) return null
            head.write(b)
            matched = if (b.toByte() == terminator[matched]) matched + 1 else if (b.toByte() == terminator[0]) 1 else 0
        }
        val lines = head.toString(Charsets.ISO_8859_1.name()).split("\r\n")
        val requestLine = lines.first().split(' ')
        if (requestLine.size < 2) return null
        val headers = HashMap<String, String>()
        for (line in lines.drop(1)) {
            val colon = line.indexOf(':')
            if (colon <= 0) continue
            headers[line.substring(0, colon).trim().lowercase()] = line.substring(colon + 1).trim()
        }
        return Request(requestLine[0].uppercase(), requestLine[1], headers)
    }

    private fun writeHead(out: OutputStream, status: Int, reason: String, headers: Map<String, String>) {
        val all = sortedMapOf<String, String>()
        all.putAll(headers)
        all["Access-Control-Allow-Origin"] = "*"
        all["Access-Control-Allow-Methods"] = "GET, HEAD, PUT, OPTIONS"
        all["Access-Control-Allow-Headers"] = "Range, Content-Type"
        all["Access-Control-Expose-Headers"] = "Content-Range, Content-Length, Accept-Ranges"
        all["Cache-Control"] = "no-store"
        all["Connection"] = "close"
        val sb = StringBuilder("HTTP/1.1 $status $reason\r\n")
        for ((k, v) in all) sb.append(k).append(": ").append(v).append("\r\n")
        sb.append("\r\n")
        out.write(sb.toString().toByteArray(Charsets.ISO_8859_1))
        out.flush()
    }

    private fun writeText(out: OutputStream, status: Int, reason: String, body: String) {
        val bytes = body.toByteArray(Charsets.UTF_8)
        writeHead(out, status, reason, mapOf("Content-Type" to "text/plain; charset=utf-8", "Content-Length" to bytes.size.toString()))
        out.write(bytes)
        out.flush()
    }
}
