package art.arcane.prism.mobilenative

import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.Base64
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

class PrismCryptException(message: String, cause: Throwable? = null) : Exception(message, cause)

/**
 * Kotlin port of the Rust reference `prism-crypto::prismcrypt` (`PrismCrypt v1`) using
 * `javax.crypto.Cipher` `AES/GCM/NoPadding`.
 *
 * Layout: `[64-byte header][chunk 0 ct+tag][chunk 1 ct+tag]...`
 * - Header: `"PRSMENC1" | version | suite | chunk_size(u32 LE) | reserved(u16) | salt(32) | HMAC-SHA256(key, header[0..48])[0..16]`
 * - Nonce: `SHA-256("prismcrypt-v1-nonce" || salt || chunk_index(u64 LE))[0..12]`
 * - AAD: `header(64) || chunk_index(u64 LE) || is_final(1)`
 */
object PrismCrypt {
    val MAGIC: ByteArray = "PRSMENC1".toByteArray(Charsets.US_ASCII)
    const val VERSION: Byte = 0x01
    const val CIPHER_SUITE_AES256_GCM_V1: Byte = 0x01
    const val HEADER_LEN = 64
    const val TAG_LEN = 16
    const val DEFAULT_CHUNK_SIZE = 65_536
    private val NONCE_DOMAIN = "prismcrypt-v1-nonce".toByteArray(Charsets.US_ASCII)

    class FileKey(val key: ByteArray, val salt: ByteArray, val chunkSize: Int) {
        init {
            if (key.size != 32) throw PrismCryptException("AES-256 key must be 32 bytes")
            if (salt.size != 32) throw PrismCryptException("file salt must be 32 bytes")
            if (chunkSize <= 0) throw PrismCryptException("chunk_size must be > 0")
        }

        fun header(): Header = Header.build(this)

        companion object {
            fun fromBase64(keyB64: String, saltB64: String, chunkSize: Int): FileKey = try {
                FileKey(Base64.getDecoder().decode(keyB64), Base64.getDecoder().decode(saltB64), chunkSize)
            } catch (e: IllegalArgumentException) {
                throw PrismCryptException("key/salt are not valid base64", e)
            }
        }
    }

    class Header private constructor(val raw: ByteArray, val chunkSize: Int, val fileSalt: ByteArray) {
        companion object {
            fun build(fk: FileKey): Header {
                val raw = ByteArray(HEADER_LEN)
                MAGIC.copyInto(raw, 0)
                raw[8] = VERSION
                raw[9] = CIPHER_SUITE_AES256_GCM_V1
                le32(fk.chunkSize).copyInto(raw, 10)
                fk.salt.copyInto(raw, 16)
                headerMac(fk.key, raw.copyOfRange(0, 48)).copyInto(raw, 48)
                return Header(raw, fk.chunkSize, fk.salt.copyOf())
            }

            fun parseAndVerify(raw: ByteArray, key: ByteArray): Header {
                if (raw.size != HEADER_LEN) throw PrismCryptException("invalid PrismCrypt header length ${raw.size}")
                if (!raw.copyOfRange(0, 8).contentEquals(MAGIC)) throw PrismCryptException("invalid PrismCrypt magic")
                if (raw[8] != VERSION) throw PrismCryptException("unsupported PrismCrypt version ${raw[8]}")
                if (raw[9] != CIPHER_SUITE_AES256_GCM_V1) throw PrismCryptException("unsupported cipher suite ${raw[9]}")
                val chunkSize = (raw[10].toInt() and 0xff) or ((raw[11].toInt() and 0xff) shl 8) or
                    ((raw[12].toInt() and 0xff) shl 16) or ((raw[13].toInt() and 0xff) shl 24)
                if (chunkSize <= 0) throw PrismCryptException("invalid chunk_size in header")
                val expected = headerMac(key, raw.copyOfRange(0, 48))
                if (!MessageDigest.isEqual(expected, raw.copyOfRange(48, 64))) {
                    throw PrismCryptException("PrismCrypt header MAC verification failed")
                }
                return Header(raw.copyOf(), chunkSize, raw.copyOfRange(16, 48))
            }

            private fun headerMac(key: ByteArray, prefix: ByteArray): ByteArray {
                val mac = Mac.getInstance("HmacSHA256")
                mac.init(SecretKeySpec(key, "HmacSHA256"))
                return mac.doFinal(prefix).copyOfRange(0, 16)
            }
        }
    }

    data class RangePlan(
        val firstChunk: Long,
        val lastChunk: Long,
        val totalChunks: Long,
        val ciphertextStart: Long,
        /** Exclusive. */
        val ciphertextEnd: Long,
        val leadingPlaintextOffset: Int,
        val expectedPlaintextLength: Int,
    )

    fun deriveChunkNonce(salt: ByteArray, chunkIndex: Long): ByteArray {
        val md = MessageDigest.getInstance("SHA-256")
        md.update(NONCE_DOMAIN)
        md.update(salt)
        md.update(le64(chunkIndex))
        return md.digest().copyOfRange(0, 12)
    }

    private fun aad(header: Header, chunkIndex: Long, isFinal: Boolean): ByteArray =
        header.raw + le64(chunkIndex) + byteArrayOf(if (isFinal) 1 else 0)

    private fun cipher(mode: Int, fk: FileKey, header: Header, chunkIndex: Long, isFinal: Boolean): Cipher {
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(mode, SecretKeySpec(fk.key, "AES"), GCMParameterSpec(TAG_LEN * 8, deriveChunkNonce(fk.salt, chunkIndex)))
        c.updateAAD(aad(header, chunkIndex, isFinal))
        return c
    }

    fun encryptChunk(fk: FileKey, header: Header, chunkIndex: Long, isFinal: Boolean, plaintext: ByteArray): ByteArray {
        if (plaintext.size > fk.chunkSize) throw PrismCryptException("plaintext chunk exceeds chunk_size")
        return cipher(Cipher.ENCRYPT_MODE, fk, header, chunkIndex, isFinal).doFinal(plaintext)
    }

    fun decryptChunk(
        fk: FileKey, header: Header, chunkIndex: Long, isFinal: Boolean,
        source: ByteArray, offset: Int = 0, length: Int = source.size,
    ): ByteArray {
        if (length < TAG_LEN) throw PrismCryptException("AES-256-GCM authentication failed at chunk $chunkIndex")
        return try {
            cipher(Cipher.DECRYPT_MODE, fk, header, chunkIndex, isFinal).doFinal(source, offset, length)
        } catch (e: AEADBadTagException) {
            throw PrismCryptException("AES-256-GCM authentication failed at chunk $chunkIndex", e)
        }
    }

    fun ciphertextSizeForPlaintext(size: Long, chunkSize: Int): Long {
        if (size == 0L) return (HEADER_LEN + TAG_LEN).toLong()
        val chunks = (size + chunkSize - 1) / chunkSize
        return HEADER_LEN + size + chunks * TAG_LEN
    }

    fun plaintextSizeForCiphertext(size: Long, chunkSize: Int): Long {
        val stride = chunkSize.toLong() + TAG_LEN
        if (size < HEADER_LEN + TAG_LEN) throw PrismCryptException("ciphertext too short to contain header and final tag")
        val body = size - HEADER_LEN
        val rem = body % stride
        if (rem != 0L && rem < TAG_LEN) throw PrismCryptException("partial trailing chunk smaller than auth tag")
        val chunks = (body + stride - 1) / stride
        return body - chunks * TAG_LEN
    }

    /** Maps plaintext `[start, end)` to chunk-aligned ciphertext bytes (mirrors Rust `map_plaintext_range_to_ciphertext`). */
    fun planRange(start: Long, end: Long, chunkSize: Int, ciphertextSize: Long): RangePlan {
        val total = plaintextSizeForCiphertext(ciphertextSize, chunkSize)
        if (start < 0 || start > end || end > total) {
            throw PrismCryptException("requested range [$start, $end) exceeds plaintext length $total")
        }
        val p = chunkSize.toLong()
        val stride = p + TAG_LEN
        val totalChunks = (ciphertextSize - HEADER_LEN + stride - 1) / stride
        if (start == end) {
            return RangePlan(0, 0, totalChunks, HEADER_LEN.toLong(), HEADER_LEN.toLong(), 0, 0)
        }
        val first = start / p
        val last = (end - 1) / p
        return RangePlan(
            firstChunk = first,
            lastChunk = last,
            totalChunks = totalChunks,
            ciphertextStart = HEADER_LEN + first * stride,
            ciphertextEnd = minOf(ciphertextSize, HEADER_LEN + (last + 1) * stride),
            leadingPlaintextOffset = (start - first * p).toInt(),
            expectedPlaintextLength = (end - start).toInt(),
        )
    }

    fun decryptRange(fk: FileKey, header: Header, plan: RangePlan, ciphertextChunks: ByteArray): ByteArray {
        if (plan.expectedPlaintextLength == 0) return ByteArray(0)
        val expected = (plan.ciphertextEnd - plan.ciphertextStart).toInt()
        if (ciphertextChunks.size != expected) {
            throw PrismCryptException("ciphertext slice length mismatch: got ${ciphertextChunks.size}, expected $expected")
        }
        val stride = header.chunkSize + TAG_LEN
        val out = java.io.ByteArrayOutputStream(plan.expectedPlaintextLength + header.chunkSize)
        var offset = 0
        var idx = plan.firstChunk
        while (idx <= plan.lastChunk) {
            val isFinal = idx + 1 == plan.totalChunks
            val remaining = ciphertextChunks.size - offset
            val len = if (isFinal) remaining else minOf(stride, remaining)
            out.write(decryptChunk(fk, header, idx, isFinal, ciphertextChunks, offset, len))
            offset += len
            idx++
        }
        val assembled = out.toByteArray()
        val s = plan.leadingPlaintextOffset
        val e = s + plan.expectedPlaintextLength
        if (e > assembled.size) throw PrismCryptException("decrypted assembly shorter than requested range")
        return assembled.copyOfRange(s, e)
    }

    fun encryptAll(fk: FileKey, plaintext: ByteArray): ByteArray {
        val header = fk.header()
        val out = java.io.ByteArrayOutputStream(ciphertextSizeForPlaintext(plaintext.size.toLong(), fk.chunkSize).toInt())
        out.write(header.raw)
        if (plaintext.isEmpty()) {
            out.write(encryptChunk(fk, header, 0, true, ByteArray(0)))
            return out.toByteArray()
        }
        val total = (plaintext.size + fk.chunkSize - 1) / fk.chunkSize
        for (i in 0 until total) {
            val s = i * fk.chunkSize
            val e = minOf(plaintext.size, s + fk.chunkSize)
            out.write(encryptChunk(fk, header, i.toLong(), i + 1 == total, plaintext.copyOfRange(s, e)))
        }
        return out.toByteArray()
    }

    fun decryptAll(fk: FileKey, ciphertext: ByteArray): ByteArray {
        if (ciphertext.size < HEADER_LEN + TAG_LEN) throw PrismCryptException("ciphertext buffer too short")
        val header = Header.parseAndVerify(ciphertext.copyOfRange(0, HEADER_LEN), fk.key)
        val plainLen = plaintextSizeForCiphertext(ciphertext.size.toLong(), header.chunkSize)
        if (plainLen == 0L) {
            decryptChunk(fk, header, 0, true, ciphertext, HEADER_LEN, ciphertext.size - HEADER_LEN)
            return ByteArray(0)
        }
        val plan = planRange(0, plainLen, header.chunkSize, ciphertext.size.toLong())
        return decryptRange(
            fk, header, plan,
            ciphertext.copyOfRange(plan.ciphertextStart.toInt(), plan.ciphertextEnd.toInt()),
        )
    }

    /** Streams a ciphertext file into a plaintext file chunk-by-chunk (constant memory). Returns the plaintext size. */
    fun decryptFile(fk: FileKey, input: File, output: File): Long {
        val ciphertextSize = input.length()
        FileInputStream(input).use { ins ->
            val headerRaw = readFully(ins, HEADER_LEN)
            val header = Header.parseAndVerify(headerRaw, fk.key)
            val plainTotal = plaintextSizeForCiphertext(ciphertextSize, header.chunkSize)
            val totalChunks = if (plainTotal == 0L) 1L else (plainTotal + header.chunkSize - 1) / header.chunkSize
            val stride = header.chunkSize + TAG_LEN
            var written = 0L
            FileOutputStream(output).use { out ->
                for (idx in 0 until totalChunks) {
                    val isFinal = idx + 1 == totalChunks
                    val len = if (isFinal) (ciphertextSize - HEADER_LEN - idx * stride).toInt() else stride
                    val chunk = readFully(ins, len)
                    val plain = decryptChunk(fk, header, idx, isFinal, chunk)
                    out.write(plain)
                    written += plain.size
                }
                out.fd.sync()
            }
            if (ins.read() != -1) throw PrismCryptException("trailing bytes after final chunk")
            if (written != plainTotal) throw PrismCryptException("decrypted $written bytes, expected $plainTotal")
            return written
        }
    }

    private fun readFully(ins: java.io.InputStream, len: Int): ByteArray {
        val buf = ByteArray(len)
        var off = 0
        while (off < len) {
            val n = ins.read(buf, off, len - off)
            if (n < 0) throw PrismCryptException("unexpected end of ciphertext file")
            off += n
        }
        return buf
    }

    internal fun le32(v: Int): ByteArray = byteArrayOf(v.toByte(), (v ushr 8).toByte(), (v ushr 16).toByte(), (v ushr 24).toByte())

    internal fun le64(v: Long): ByteArray = ByteArray(8) { i -> (v ushr (8 * i)).toByte() }
}
