package art.arcane.prism.mobilenative

import org.json.JSONObject
import java.io.File
import java.security.MessageDigest
import java.util.Base64

/** Rust-generated `PrismCrypt v1` vectors (`crates/prism-crypto/tests/cross_language_vectors.rs`). */
data class Vector(
    val name: String,
    val chunkSize: Int,
    val keyB64: String,
    val saltB64: String,
    val plaintextSize: Int,
    val plaintextSha256: String,
    val ciphertext: ByteArray,
    val ciphertextSha256: String,
    val headerHex: String,
    val nonces: List<Pair<Long, String>>,
    val ranges: List<Map<String, Long>>,
) {
    val key: ByteArray get() = Base64.getDecoder().decode(keyB64)
    val salt: ByteArray get() = Base64.getDecoder().decode(saltB64)
    val plaintext: ByteArray get() = patternPlaintext(plaintextSize)
    fun fileKey() = PrismCrypt.FileKey(key, salt, chunkSize)
    fun params(id: String = "00000000-0000-4000-8000-${name.hashCode().toUInt().toString(16).padStart(12, '0')}") =
        DecryptionParams(id, keyB64, saltB64, chunkSize, ciphertext.size.toLong(), plaintextSize.toLong())
}

fun patternPlaintext(len: Int): ByteArray = ByteArray(len) { i -> ((i * 31 + 7) % 251).toByte() }

fun hex(b: ByteArray): String = b.joinToString("") { "%02x".format(it) }

fun sha256Hex(b: ByteArray): String = hex(MessageDigest.getInstance("SHA-256").digest(b))

fun loadVectors(): List<Vector> {
    val path = System.getProperty("prism.vectors") ?: error("prism.vectors system property not set")
    val root = JSONObject(File(path).readText())
    check(root.getString("format") == "PrismCrypt v1")
    val arr = root.getJSONArray("vectors")
    return (0 until arr.length()).map { i ->
        val v = arr.getJSONObject(i)
        val nonces = v.getJSONArray("nonces")
        val ranges = v.getJSONArray("ranges")
        Vector(
            name = v.getString("name"),
            chunkSize = v.getInt("chunk_size"),
            keyB64 = v.getString("key_b64"),
            saltB64 = v.getString("salt_b64"),
            plaintextSize = v.getInt("plaintext_size"),
            plaintextSha256 = v.getString("plaintext_sha256_hex"),
            ciphertext = Base64.getDecoder().decode(v.getString("ciphertext_b64")),
            ciphertextSha256 = v.getString("ciphertext_sha256_hex"),
            headerHex = v.getString("header_hex"),
            nonces = (0 until nonces.length()).map { n ->
                nonces.getJSONObject(n).let { it.getLong("chunk_index") to it.getString("nonce_hex") }
            },
            ranges = (0 until ranges.length()).map { r ->
                val o = ranges.getJSONObject(r)
                o.keys().asSequence().associateWith { o.getLong(it) }
            },
        )
    }
}
