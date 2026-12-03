package art.arcane.prism.mobilenative

/** Native mirror of the worker's `S3DecryptionParamsDto`. */
data class DecryptionParams(
    val sourceObjectId: String,
    val fileKeyB64: String,
    val fileSaltB64: String,
    val chunkSize: Int,
    val ciphertextSize: Long,
    val plaintextSize: Long,
) {
    fun fileKey(): PrismCrypt.FileKey = PrismCrypt.FileKey.fromBase64(fileKeyB64, fileSaltB64, chunkSize)

    /** Vault filename: the object id restricted to a safe character set (never a path). */
    val vaultFileName: String
        get() = sourceObjectId.filter { it.isLetterOrDigit() || it == '-' } + ".bin"

    companion object {
        /** Builds params from a snake_case DTO map (values from JSON: String / Number). */
        fun fromMap(map: Map<String, Any?>): DecryptionParams {
            fun str(key: String): String = (map[key] as? String)?.takeIf { it.isNotEmpty() }
                ?: throw PrismCryptException("decryption.$key is missing")
            fun num(key: String): Long {
                val n = map[key] as? Number ?: throw PrismCryptException("decryption.$key is missing")
                val d = n.toDouble()
                if (d < 0 || d != Math.floor(d)) throw PrismCryptException("decryption.$key is invalid")
                return n.toLong()
            }
            val suite = map["cipher_suite"] as? String
            if (suite != null && suite != "aes256_gcm_v1") throw PrismCryptException("unsupported cipher suite $suite")
            val chunk = num("chunk_size_bytes")
            if (chunk <= 0 || chunk > Int.MAX_VALUE) throw PrismCryptException("invalid chunk_size_bytes")
            return DecryptionParams(
                sourceObjectId = str("source_object_id"),
                fileKeyB64 = str("file_key_b64"),
                fileSaltB64 = str("file_salt_b64"),
                chunkSize = chunk.toInt(),
                ciphertextSize = num("ciphertext_size_bytes"),
                plaintextSize = num("plaintext_size_bytes"),
            )
        }
    }
}
