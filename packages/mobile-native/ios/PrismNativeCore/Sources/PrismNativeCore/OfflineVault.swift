import Foundation

/// On-device store of *decrypted* media for zero-CPU, airplane-mode playback and reading.
///
/// Encrypted objects are downloaded straight from S3 to a temporary file, decrypted chunk-by-chunk
/// (constant memory) into `<vault>/<source_object_id>.bin`, excluded from iCloud/iTunes backup, and
/// protected with `completeUntilFirstUserAuthentication` so background audio keeps working while the
/// device is locked. `wipe()` is called on logout.
public final class OfflineVault: @unchecked Sendable {
    public let directory: URL
    private let session: URLSession

    public init(directory: URL, session: URLSession = .shared) {
        self.directory = directory
        self.session = session
    }

    /// Default location: `Application Support/PrismOfflineVault`.
    public static func defaultDirectory() throws -> URL {
        let base = try FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        return base.appendingPathComponent("PrismOfflineVault", isDirectory: true)
    }

    public func fileURL(for params: PrismDecryptionParams) -> URL {
        directory.appendingPathComponent(params.vaultFileName, isDirectory: false)
    }

    public func fileURL(forSourceObjectId id: String) -> URL {
        fileURL(for: PrismDecryptionParams(
            sourceObjectId: id, fileKeyBase64: "", fileSaltBase64: "", chunkSize: 1, ciphertextSize: 0, plaintextSize: 0))
    }

    /// Returns the vault file if a complete decrypted copy (matching the expected plaintext size) exists.
    public func existingCopy(for params: PrismDecryptionParams) -> URL? {
        completeFile(fileURL(for: params), bytes: params.plaintextSize)
    }

    public func contains(_ entry: OfflineManifestEntry) -> Bool {
        guard let bytes = UInt64(exactly: entry.bytes) else { return false }
        return completeFile(fileURL(forSourceObjectId: entry.sourceObjectId), bytes: bytes) != nil
    }

    private func completeFile(_ url: URL, bytes: UInt64) -> URL? {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              attributes[.type] as? FileAttributeType == .typeRegular,
              (attributes[.size] as? NSNumber)?.uint64Value == bytes
        else { return nil }
        return url
    }

    @discardableResult
    public func download(presignedUrl: URL, params: PrismDecryptionParams) async throws -> URL {
        try ensureDirectory()
        let fileKey = try params.fileKey()
        var request = URLRequest(url: presignedUrl)
        request.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        let (tempCiphertext, response) = try await session.prismDownload(for: request)
        defer { try? FileManager.default.removeItem(at: tempCiphertext) }
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200 else { throw PrismCryptError.io("S3 download returned HTTP \(status)") }

        let target = fileURL(for: params)
        let partial = target.appendingPathExtension("part")
        try? FileManager.default.removeItem(at: partial)
        do {
            let written = try PrismCrypt.decryptFile(fileKey: fileKey, input: tempCiphertext, output: partial)
            guard written == params.plaintextSize else {
                throw PrismCryptError.invalidCiphertextSize("decrypted \(written) bytes, expected \(params.plaintextSize)")
            }
        } catch {
            try? FileManager.default.removeItem(at: partial)
            throw error
        }
        try? FileManager.default.removeItem(at: target)
        try FileManager.default.moveItem(at: partial, to: target)
        try protect(target)
        return target
    }

    public func remove(sourceObjectId: String) throws {
        let url = fileURL(forSourceObjectId: sourceObjectId)
        if FileManager.default.fileExists(atPath: url.path) {
            try FileManager.default.removeItem(at: url)
        }
    }

    /// Deletes every decrypted file. Returns how many files were removed.
    @discardableResult
    public func wipe() throws -> Int {
        guard FileManager.default.fileExists(atPath: directory.path) else { return 0 }
        let entries = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        for entry in entries { try FileManager.default.removeItem(at: entry) }
        return entries.count
    }

    public func usage() throws -> (files: Int, bytes: UInt64) {
        guard FileManager.default.fileExists(atPath: directory.path) else { return (0, 0) }
        let entries = try FileManager.default.contentsOfDirectory(
            at: directory, includingPropertiesForKeys: [.fileSizeKey])
        var bytes: UInt64 = 0
        for entry in entries {
            bytes += UInt64((try? entry.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
        }
        return (entries.count, bytes)
    }

    func ensureDirectory() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        var dir = directory
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try dir.setResourceValues(values)
    }

    func protect(_ file: URL) throws {
        var url = file
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try url.setResourceValues(values)
        #if os(iOS)
        try FileManager.default.setAttributes(
            [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: file.path)
        #endif
    }
}
