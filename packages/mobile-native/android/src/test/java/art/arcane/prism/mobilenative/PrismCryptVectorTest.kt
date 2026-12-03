package art.arcane.prism.mobilenative

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** Verifies the Kotlin `javax.crypto` PrismCrypt v1 port bit-for-bit against the Rust reference. */
class PrismCryptVectorTest {
    @get:Rule val tmp = TemporaryFolder()

    private val vectors = loadVectors()

    private inline fun assertRejects(message: String, block: () -> Unit) {
        try {
            block()
            fail("expected PrismCryptException: $message")
        } catch (_: PrismCryptException) {
        }
    }

    @Test fun vectorsCoverExpectedCases() {
        assertEquals(7, vectors.size)
        assertTrue(vectors.any { it.plaintextSize == 0 })
        assertTrue(vectors.any { it.chunkSize == PrismCrypt.DEFAULT_CHUNK_SIZE && it.plaintextSize > 65_536 })
    }

    @Test fun headerAndNoncesMatchRust() {
        for (v in vectors) {
            assertEquals(v.name, v.headerHex, hex(v.fileKey().header().raw))
            val parsed = PrismCrypt.Header.parseAndVerify(v.ciphertext.copyOfRange(0, 64), v.key)
            assertEquals(v.name, v.chunkSize, parsed.chunkSize)
            assertArrayEquals(v.name, v.salt, parsed.fileSalt)
            for ((idx, expected) in v.nonces) {
                assertEquals("${v.name} nonce $idx", expected, hex(PrismCrypt.deriveChunkNonce(v.salt, idx)))
            }
        }
    }

    @Test fun kotlinEncryptionIsBitIdenticalToRust() {
        for (v in vectors) {
            val plain = v.plaintext
            assertEquals("${v.name} plaintext pattern", v.plaintextSha256, sha256Hex(plain))
            val enc = PrismCrypt.encryptAll(v.fileKey(), plain)
            assertEquals(v.name, v.ciphertextSha256, sha256Hex(enc))
            assertArrayEquals("${v.name}: Kotlin ciphertext differs from Rust", v.ciphertext, enc)
            assertEquals(v.name, v.ciphertext.size.toLong(), PrismCrypt.ciphertextSizeForPlaintext(plain.size.toLong(), v.chunkSize))
        }
    }

    @Test fun kotlinDecryptsRustCiphertext() {
        for (v in vectors) {
            val fk = PrismCrypt.FileKey.fromBase64(v.keyB64, v.saltB64, v.chunkSize)
            val dec = PrismCrypt.decryptAll(fk, v.ciphertext)
            assertEquals(v.name, v.plaintextSize, dec.size)
            assertEquals(v.name, v.plaintextSha256, sha256Hex(dec))
            assertEquals(v.name, v.plaintextSize.toLong(), PrismCrypt.plaintextSizeForCiphertext(v.ciphertext.size.toLong(), v.chunkSize))
        }
    }

    @Test fun rangePlansAndRangeDecryptionMatchRust() {
        var checked = 0
        for (v in vectors) {
            val fk = v.fileKey()
            val header = fk.header()
            val plain = v.plaintext
            for (r in v.ranges) {
                val start = r.getValue("plaintext_start")
                val end = r.getValue("plaintext_end")
                val plan = PrismCrypt.planRange(start, end, v.chunkSize, v.ciphertext.size.toLong())
                assertEquals(v.name, r["first_chunk"], plan.firstChunk)
                assertEquals(v.name, r["last_chunk"], plan.lastChunk)
                assertEquals(v.name, r["total_chunks"], plan.totalChunks)
                assertEquals(v.name, r["ciphertext_start"], plan.ciphertextStart)
                assertEquals(v.name, r["ciphertext_end"], plan.ciphertextEnd)
                assertEquals(v.name, r["leading_plaintext_offset"], plan.leadingPlaintextOffset.toLong())
                val slice = v.ciphertext.copyOfRange(plan.ciphertextStart.toInt(), plan.ciphertextEnd.toInt())
                assertArrayEquals("${v.name} [$start,$end)", plain.copyOfRange(start.toInt(), end.toInt()),
                    PrismCrypt.decryptRange(fk, header, plan, slice))
                checked++
            }
        }
        assertTrue(checked > 20)
    }

    @Test fun tamperingIsRejected() {
        val v = vectors.first { it.name == "multi_chunk_partial_tail" }
        val fk = v.fileKey()
        assertRejects("header bit flip") { PrismCrypt.decryptAll(fk, v.ciphertext.copyOf().also { it[10] = (it[10].toInt() xor 1).toByte() }) }
        assertRejects("tag bit flip") {
            PrismCrypt.decryptAll(fk, v.ciphertext.copyOf().also { it[it.size - 1] = (it[it.size - 1].toInt() xor 0x80).toByte() })
        }
        val stride = v.chunkSize + PrismCrypt.TAG_LEN
        val swapped = v.ciphertext.copyOf()
        v.ciphertext.copyInto(swapped, 64, 64 + stride, 64 + 2 * stride)
        v.ciphertext.copyInto(swapped, 64 + stride, 64, 64 + stride)
        assertRejects("chunk swap") { PrismCrypt.decryptAll(fk, swapped) }
        assertRejects("truncation at chunk boundary") { PrismCrypt.decryptAll(fk, v.ciphertext.copyOfRange(0, 64 + 2 * stride)) }
        assertRejects("wrong key") { PrismCrypt.decryptAll(PrismCrypt.FileKey(ByteArray(32) { 9 }, v.salt, v.chunkSize), v.ciphertext) }
    }

    @Test fun streamingFileDecryptionMatchesVectors() {
        for (v in vectors) {
            val input = tmp.newFile("${v.name}.enc").apply { writeBytes(v.ciphertext) }
            val output = tmp.newFile("${v.name}.bin")
            assertEquals(v.name, v.plaintextSize.toLong(), PrismCrypt.decryptFile(v.fileKey(), input, output))
            assertEquals(v.name, v.plaintextSha256, sha256Hex(output.readBytes()))
        }
    }

    @Test fun byteRangeParsingMatchesDesktopSemantics() {
        assertEquals(ByteRange.Satisfiable(0, 99, false), ByteRange.parse(null, 100))
        assertEquals(ByteRange.Satisfiable(0, 99, true), ByteRange.parse("bytes=0-", 100))
        assertEquals(ByteRange.Satisfiable(10, 20, true), ByteRange.parse("bytes=10-20", 100))
        assertEquals(ByteRange.Satisfiable(90, 99, true), ByteRange.parse("bytes=90-500", 100))
        assertEquals(ByteRange.Satisfiable(90, 99, true), ByteRange.parse("bytes=-10", 100))
        assertEquals(ByteRange.Satisfiable(0, 99, true), ByteRange.parse("bytes=-500", 100))
        assertEquals(ByteRange.Satisfiable(5, 9, true), ByteRange.parse("bytes=5-9, 20-30", 100))
        assertEquals(ByteRange.NotSatisfiable, ByteRange.parse("bytes=100-", 100))
        assertEquals(ByteRange.NotSatisfiable, ByteRange.parse("bytes=20-10", 100))
        assertEquals(ByteRange.NotSatisfiable, ByteRange.parse("bytes=-0", 100))
        assertEquals(ByteRange.NotSatisfiable, ByteRange.parse("items=0-1", 100))
        assertEquals(ByteRange.Empty, ByteRange.parse("bytes=0-1", 0))
    }

    @Test fun decryptionParamsParseWorkerDto() {
        val map = mapOf<String, Any?>(
            "source_object_id" to "1b4e28ba-2fa1-11d2-883f-0016d3cca427",
            "file_key_b64" to java.util.Base64.getEncoder().encodeToString(ByteArray(32) { 1 }),
            "file_salt_b64" to java.util.Base64.getEncoder().encodeToString(ByteArray(32) { 2 }),
            "chunk_size_bytes" to 65536,
            "ciphertext_size_bytes" to 1104L,
            "plaintext_size_bytes" to 1024.0,
            "cipher_suite" to "aes256_gcm_v1",
        )
        val p = DecryptionParams.fromMap(map)
        assertEquals(65536, p.chunkSize)
        assertEquals(1024L, p.plaintextSize)
        assertEquals("1b4e28ba-2fa1-11d2-883f-0016d3cca427.bin", p.vaultFileName)
        p.fileKey()
        assertEquals("etcpasswd.bin", DecryptionParams.fromMap(map + ("source_object_id" to "../../etc/passwd")).vaultFileName)
        assertRejects("bad suite") { DecryptionParams.fromMap(map + ("cipher_suite" to "chacha")) }
    }
}
