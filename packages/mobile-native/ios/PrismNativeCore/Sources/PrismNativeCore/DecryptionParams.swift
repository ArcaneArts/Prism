import Foundation

/// Native mirror of the worker's `S3DecryptionParamsDto`.
public struct PrismDecryptionParams: Sendable, Equatable {
    public let sourceObjectId: String
    public let fileKeyBase64: String
    public let fileSaltBase64: String
    public let chunkSize: UInt32
    public let ciphertextSize: UInt64
    public let plaintextSize: UInt64

    public init(
        sourceObjectId: String, fileKeyBase64: String, fileSaltBase64: String, chunkSize: UInt32,
        ciphertextSize: UInt64, plaintextSize: UInt64
    ) {
        self.sourceObjectId = sourceObjectId
        self.fileKeyBase64 = fileKeyBase64
        self.fileSaltBase64 = fileSaltBase64
        self.chunkSize = chunkSize
        self.ciphertextSize = ciphertextSize
        self.plaintextSize = plaintextSize
    }

    /// Parses the snake_case JSON object produced by the worker API (`S3DecryptionParamsDto`).
    public init(json: [String: Any]) throws {
        func string(_ key: String) throws -> String {
            guard let v = json[key] as? String, !v.isEmpty else {
                throw PrismCryptError.invalidKey("decryption.\(key) is missing")
            }
            return v
        }
        func number(_ key: String) throws -> UInt64 {
            if let n = json[key] as? NSNumber, n.int64Value >= 0 { return n.uint64Value }
            if let i = json[key] as? Int, i >= 0 { return UInt64(i) }
            if let d = json[key] as? Double, d >= 0, d.rounded() == d { return UInt64(d) }
            throw PrismCryptError.invalidKey("decryption.\(key) is missing or negative")
        }
        if let suite = json["cipher_suite"] as? String, suite != "aes256_gcm_v1" {
            throw PrismCryptError.invalidKey("unsupported cipher suite \(suite)")
        }
        let chunk = try number("chunk_size_bytes")
        guard chunk > 0, chunk <= UInt64(UInt32.max) else { throw PrismCryptError.invalidKey("invalid chunk_size_bytes") }
        self.init(
            sourceObjectId: try string("source_object_id"),
            fileKeyBase64: try string("file_key_b64"),
            fileSaltBase64: try string("file_salt_b64"),
            chunkSize: UInt32(chunk),
            ciphertextSize: try number("ciphertext_size_bytes"),
            plaintextSize: try number("plaintext_size_bytes"))
    }

    public func fileKey() throws -> PrismCryptFileKey {
        try PrismCryptFileKey(keyBase64: fileKeyBase64, saltBase64: fileSaltBase64, chunkSize: chunkSize)
    }

    /// Vault filename: the object id restricted to a safe character set (never a path).
    public var vaultFileName: String {
        let allowed = sourceObjectId.unicodeScalars.filter {
            CharacterSet.alphanumerics.contains($0) || $0 == "-"
        }
        return String(String.UnicodeScalarView(allowed)) + ".bin"
    }
}
