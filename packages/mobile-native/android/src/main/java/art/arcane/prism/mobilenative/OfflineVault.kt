package art.arcane.prism.mobilenative

import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/**
 * On-device store of *decrypted* media for zero-CPU, airplane-mode playback and reading.
 * Encrypted objects are downloaded to app-private cache, decrypted chunk-by-chunk into
 * `<filesDir>/prism-offline-vault/<source_object_id>.bin` (app-private, excluded from backup via
 * `data_extraction_rules`), and wiped on logout.
 */
class OfflineVault(val directory: File) {
    fun fileFor(params: DecryptionParams): File = File(directory, params.vaultFileName)

    fun fileForSourceObjectId(id: String): File =
        File(directory, id.filter { it.isLetterOrDigit() || it == '-' } + ".bin")

    /** Returns the vault file if a complete decrypted copy (matching the expected plaintext size) exists. */
    fun existingCopy(params: DecryptionParams): File? =
        completeFile(fileFor(params), params.plaintextSize)

    fun contains(entry: ManifestEntry): Boolean =
        completeFile(fileForSourceObjectId(entry.sourceObjectId), entry.bytes) != null

    private fun completeFile(file: File, bytes: Long): File? = file.takeIf { it.isFile && it.length() == bytes }

    fun download(presignedUrl: String, params: DecryptionParams, tempDir: File = directory): File {
        if (!directory.isDirectory && !directory.mkdirs()) throw PrismCryptException("cannot create vault directory")
        val fileKey = params.fileKey()
        val encrypted = File.createTempFile("prism-dl-", ".enc", tempDir.also { it.mkdirs() })
        val partial = File(directory, params.vaultFileName + ".part")
        try {
            val conn = URL(presignedUrl).openConnection() as HttpURLConnection
            try {
                conn.connectTimeout = 15_000
                conn.readTimeout = 60_000
                conn.useCaches = false
                val status = conn.responseCode
                if (status != 200) throw PrismCryptException("S3 download returned HTTP $status")
                conn.inputStream.use { ins -> encrypted.outputStream().use { ins.copyTo(it, 256 * 1024) } }
            } finally {
                conn.disconnect()
            }
            val written = PrismCrypt.decryptFile(fileKey, encrypted, partial)
            if (written != params.plaintextSize) {
                throw PrismCryptException("decrypted $written bytes, expected ${params.plaintextSize}")
            }
            val target = fileFor(params)
            target.delete()
            if (!partial.renameTo(target)) throw PrismCryptException("failed to finalize vault file")
            return target
        } catch (e: Exception) {
            partial.delete()
            throw e
        } finally {
            encrypted.delete()
        }
    }

    fun remove(sourceObjectId: String): Boolean = fileForSourceObjectId(sourceObjectId).delete()

    /** Deletes every decrypted file. Returns how many files were removed. */
    fun wipe(): Int {
        val files = directory.listFiles() ?: return 0
        var removed = 0
        for (f in files) if (f.deleteRecursively()) removed++
        return removed
    }

    fun usage(): Pair<Int, Long> {
        val files = directory.listFiles()?.filter { it.isFile } ?: return 0 to 0L
        return files.size to files.sumOf { it.length() }
    }
}
