import Foundation

/// Background offline sync: makes the vault match the worker's plan
/// (`GET /api/v1/offline/plan?device_id=`) without the app open, the same way the web layer's
/// `reconcile` does (removals first, then downloads in plan order, then a holdings report).
/// Foundation only: BGTaskScheduler runs it in the app, and `swift test` drives it on macOS.

/// What the user chose in Settings → Offline for this device.
public struct OfflineSyncSettings: Codable, Equatable, Sendable {
    public var enabled: Bool
    public var deviceId: String
    public var wifiOnly: Bool
    public var chargingOnly: Bool

    public init(enabled: Bool, deviceId: String, wifiOnly: Bool = true, chargingOnly: Bool = false) {
        self.enabled = enabled
        self.deviceId = deviceId
        self.wifiOnly = wifiOnly
        self.chargingOnly = chargingOnly
    }
}

/// When the next background run may start. BGTaskScheduler can't wait for Wi-Fi, so `wifiOnly` is
/// checked against the live network path when a run starts and between slices.
public struct OfflineSyncSchedule: Equatable, Sendable {
    public let requiresExternalPower: Bool
    public let earliestBegin: Date

    public static let interval: TimeInterval = 6 * 60 * 60

    /// Nil when sync is off. After failed runs, backs off 1, 2, 4… minutes (at most six hours).
    public static func next(_ settings: OfflineSyncSettings, now: Date, failedRuns: Int) -> OfflineSyncSchedule? {
        guard settings.enabled else { return nil }
        let wait = failedRuns > 0 ? backoff(attempt: failedRuns - 1) : interval
        return OfflineSyncSchedule(requiresExternalPower: settings.chargingOnly, earliestBegin: now.addingTimeInterval(wait))
    }

    public static func backoff(attempt: Int) -> TimeInterval {
        min(60 * pow(2, Double(min(max(0, attempt), 16))), interval)
    }
}

/// One vault file and the plan entry it came from.
public struct OfflineManifestEntry: Codable, Equatable, Sendable {
    public let mediaFileId: String
    public let sourceObjectId: String
    public let bytes: Int64

    public init(mediaFileId: String, sourceObjectId: String, bytes: Int64) {
        self.mediaFileId = mediaFileId
        self.sourceObjectId = sourceObjectId
        self.bytes = bytes
    }
}

/// Which media files the vault holds (the vault itself stores by source object). A JSON file next
/// to the vault, so background runs and "Sync now" see the same thing.
public final class OfflineManifest: @unchecked Sendable {
    private let url: URL
    private let lock = NSLock()

    public init(url: URL) {
        self.url = url
    }

    public func list() -> [OfflineManifestEntry] {
        lock.withLock { read() }
    }

    public func put(_ entry: OfflineManifestEntry) throws {
        try lock.withLock { try write(read().filter { $0.mediaFileId != entry.mediaFileId } + [entry]) }
    }

    public func remove(_ mediaFileId: String) throws {
        try lock.withLock { try write(read().filter { $0.mediaFileId != mediaFileId }) }
    }

    /// Adds entries the app's web layer recorded before background sync existed.
    public func adopt(_ entries: [OfflineManifestEntry], present: (OfflineManifestEntry) -> Bool) throws {
        try lock.withLock {
            let current = read()
            let known = Set(current.map(\.mediaFileId))
            let added = entries.filter { !known.contains($0.mediaFileId) && present($0) }
            if !added.isEmpty { try write(current + added) }
        }
    }

    private func read() -> [OfflineManifestEntry] {
        guard let data = try? Data(contentsOf: url) else { return [] }
        return (try? JSONDecoder().decode([OfflineManifestEntry].self, from: data)) ?? []
    }

    private func write(_ entries: [OfflineManifestEntry]) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(entries).write(to: url, options: .atomic)
    }
}

public struct OfflineSyncFailure: Equatable, Sendable, Codable {
    public let mediaFileId: String
    public let title: String
    public let error: String
}

public struct OfflineSyncReport: Equatable, Sendable, Codable {
    public static let sessionChanged = "session changed"
    public let downloaded: [String]
    public let removed: [String]
    public let failed: [OfflineSyncFailure]
    public let heldFiles: Int
    public let heldBytes: Int64
    /// Why the run ended early ("stopped", "not signed in", "waiting for Wi-Fi"), or nil.
    public let stoppedReason: String?
    /// A download hit a network or server error; its partial download waits for the next run.
    public let retry: Bool
}

/// A network or server problem worth retrying later (as opposed to "this file can't be stored").
public struct TransientSyncError: Error, LocalizedError, Equatable {
    public let message: String
    public var errorDescription: String? { message }
}

public final class OfflineSyncEngine: @unchecked Sendable {
    public typealias SessionProvider = @Sendable () async throws -> CarSession?

    private let session: SessionProvider
    private let vault: OfflineVault
    private let manifest: OfflineManifest
    private let partialDir: URL
    private let urlSession: URLSession
    private let freeBytes: () -> Int64
    private let sliceBytes: Int64

    public init(
        session: @escaping SessionProvider,
        vault: OfflineVault,
        manifest: OfflineManifest,
        partialDir: URL,
        urlSession: URLSession = .shared,
        freeBytes: (() -> Int64)? = nil,
        sliceBytes: Int64 = 4 << 20
    ) {
        self.session = session
        self.vault = vault
        self.manifest = manifest
        self.partialDir = partialDir
        self.urlSession = urlSession
        self.freeBytes = freeBytes ?? {
            let parent = partialDir.deletingLastPathComponent()
            #if os(tvOS)
            let values = try? parent.resourceValues(forKeys: [.volumeAvailableCapacityKey])
            return values?.volumeAvailableCapacity.map(Int64.init) ?? Int64.max
            #else
            let values = try? parent.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            return values?.volumeAvailableCapacityForImportantUsage ?? Int64.max
            #endif
        }
        self.sliceBytes = max(1, sliceBytes)
    }

    private struct Stopped: Error { let reason: String }
    private struct SessionChanged: Error {}

    @discardableResult
    private func current(_ owner: CarSession) async throws -> CarSession {
        guard let candidate = try await session(), candidate.baseURL == owner.baseURL,
              candidate.deviceId == owner.deviceId, candidate.linkKey == owner.linkKey,
              owner.linkKey?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false || candidate.accessToken == owner.accessToken
        else { throw SessionChanged() }
        return candidate
    }

    private struct Plan: Decodable {
        let deviceId: String
        let totalBytes: Int64
        let files: [PlannedFile]
    }

    private struct PlannedFile: Decodable {
        let mediaFileId: String
        let itemId: String
        let title: String
        let sizeBytes: Int64
    }

    /// One sync. `stopReason` is asked between files and slices ("waiting for Wi-Fi", the system
    /// ending the task); a non-nil answer ends the run after the report. Throws
    /// `TransientSyncError` when the plan or the report can't reach the worker.
    public func run(
        deviceId: String,
        stopReason: @escaping () -> String? = { nil },
        onProgress: @escaping (String, Int, Int) -> Void = { _, _, _ in }
    ) async throws -> OfflineSyncReport {
        guard let owner = try await session() else { return report([], [], [], stopped: "not signed in", retry: false, copies: []) }
        do {
            return try await sync(owner, deviceId: deviceId, stopReason: stopReason, onProgress: onProgress)
        } catch is SessionChanged {
            return report([], [], [], stopped: OfflineSyncReport.sessionChanged, retry: false, copies: [])
        }
    }

    private func sync(
        _ owner: CarSession, deviceId: String, stopReason: () -> String?, onProgress: (String, Int, Int) -> Void
    ) async throws -> OfflineSyncReport {
        if let reason = stopReason() { return report([], [], [], stopped: reason, retry: false) }
        let plan = try await planFiles(owner, deviceId: deviceId)
        let wanted = Dictionary(uniqueKeysWithValues: plan.map { ($0.mediaFileId, $0.sizeBytes) })
        let entries = manifest.list()
        let retained = entries.filter { wanted[$0.mediaFileId] == $0.bytes && vault.contains($0) }
        let objects = Set(retained.map(\.sourceObjectId))
        let held = Set(retained.map(\.mediaFileId))
        var removed: [String] = []
        var downloaded: [String] = []
        var failed: [OfflineSyncFailure] = []
        var retry = false
        func finish(_ stopped: String?) async throws -> OfflineSyncReport {
            let copies = manifest.list().filter(vault.contains)
            try await sendReport(current(owner), deviceId: deviceId, held: copies)
            try await current(owner)
            return report(downloaded, removed, failed, stopped: stopped, retry: retry, copies: copies)
        }
        for entry in entries where !held.contains(entry.mediaFileId) {
            if let reason = stopReason() { return try await finish(reason) }
            try await current(owner)
            if !objects.contains(entry.sourceObjectId) {
                try vault.remove(sourceObjectId: entry.sourceObjectId)
            }
            try manifest.remove(entry.mediaFileId)
            if wanted[entry.mediaFileId] == nil { removed.append(entry.mediaFileId) }
        }
        let todo = plan.filter { !held.contains($0.mediaFileId) }
        for (i, file) in todo.enumerated() {
            if let reason = stopReason() { return try await finish(reason) }
            try await current(owner)
            onProgress(file.title, i, todo.count)
            do {
                try await download(file, owner: owner, deviceId: deviceId, stopReason: stopReason)
                downloaded.append(file.mediaFileId)
            } catch let changed as SessionChanged {
                throw changed
            } catch let stop as Stopped {
                return try await finish(stop.reason)
            } catch let e as TransientSyncError {
                retry = true
                failed.append(OfflineSyncFailure(mediaFileId: file.mediaFileId, title: file.title, error: e.message))
            } catch {
                let message = (error as? LocalizedError)?.errorDescription ?? "\(error)"
                failed.append(OfflineSyncFailure(mediaFileId: file.mediaFileId, title: file.title, error: message))
            }
        }
        return try await finish(nil)
    }

    private func report(
        _ downloaded: [String], _ removed: [String], _ failed: [OfflineSyncFailure], stopped: String?, retry: Bool,
        copies: [OfflineManifestEntry]? = nil
    ) -> OfflineSyncReport {
        let held = copies ?? manifest.list().filter(vault.contains)
        return OfflineSyncReport(
            downloaded: downloaded, removed: removed, failed: failed,
            heldFiles: held.count, heldBytes: held.reduce(0) { $0 + $1.bytes }, stoppedReason: stopped, retry: retry)
    }

    private func planFiles(_ s: CarSession, deviceId: String) async throws -> [PlannedFile] {
        var comps = URLComponents(url: s.baseURL.appendingPathComponent("api/v1/offline/plan"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [URLQueryItem(name: "device_id", value: deviceId)]
        let data = try await call(s, method: "GET", url: comps.url!, body: nil)
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let invalid = TransientSyncError(message: "Prism returned an invalid offline plan for this device")
        guard let plan = try? decoder.decode(Plan.self, from: data), plan.deviceId == deviceId else { throw invalid }
        var remaining = plan.totalBytes
        var seen = Set<String>()
        for file in plan.files {
            guard !file.mediaFileId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  !file.itemId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  seen.insert(file.mediaFileId).inserted, file.sizeBytes >= 0, file.sizeBytes <= remaining
            else { throw invalid }
            remaining -= file.sizeBytes
        }
        guard remaining == 0 else { throw invalid }
        return plan.files
    }

    private func deviceURL(_ session: CarSession, deviceId: String, action: String) throws -> URL {
        let devices = session.baseURL.appendingPathComponent("api/v1/offline/devices")
        guard var parts = URLComponents(url: devices, resolvingAgainstBaseURL: false),
              let id = deviceId.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~")))
        else { throw PrismCryptError.io("Invalid offline device URL") }
        parts.percentEncodedPath += "/\(id)/\(action)"
        guard let url = parts.url else { throw PrismCryptError.io("Invalid offline device URL") }
        return url
    }

    private func sendReport(_ s: CarSession, deviceId: String, held: [OfflineManifestEntry]) async throws {
        let files = held.map { ["media_file_id": $0.mediaFileId, "size_bytes": $0.bytes] as [String: Any] }
        let url = try deviceURL(s, deviceId: deviceId, action: "report")
        _ = try await call(s, method: "POST", url: url, body: ["files": files])
    }

    private func download(_ file: PlannedFile, owner: CarSession, deviceId: String, stopReason: () -> String?) async throws {
        let authorized = try await current(owner)
        let body: [String: Any] = [
            "item_id": file.itemId,
            "media_file_id": file.mediaFileId,
        ]
        let url = try deviceURL(authorized, deviceId: deviceId, action: "download")
        let data = try await call(authorized, method: "POST", url: url, body: body)
        guard let res = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw TransientSyncError(message: "Prism returned an invalid offline response")
        }
        guard res["delivery"] as? String == "s3_direct", let dec = res["decryption"] as? [String: Any],
              let stream = (res["stream_url"] as? String).flatMap(URL.init(string:))
        else {
            throw PrismCryptError.io("\"\(file.title)\" isn't on encrypted S3, and this device's offline vault only stores encrypted S3 files")
        }
        let params = try PrismDecryptionParams(json: dec)
        let partial = partialDir.appendingPathComponent(params.vaultFileName + ".enc.part")
        let have = Int64((try? FileManager.default.attributesOfItem(atPath: partial.path)[.size] as? NSNumber)?.int64Value ?? 0)
        // Ciphertext waits in the partial file; the decrypted copy needs as much again.
        let need = (Int64(params.ciphertextSize) - min(have, Int64(params.ciphertextSize))) + Int64(params.plaintextSize)
        if need > freeBytes() { throw PrismCryptError.io("Not enough space on this device for \"\(file.title)\"") }
        try await fetchCiphertext(stream, params: params, partial: partial, owner: owner, stopReason: stopReason)
        try await current(owner)

        let target = vault.fileURL(for: params)
        let decrypting = target.appendingPathExtension("part")
        try vault.ensureDirectory()
        defer { try? FileManager.default.removeItem(at: decrypting) }
        do {
            let written = try PrismCrypt.decryptFile(fileKey: try params.fileKey(), input: partial, output: decrypting)
            guard written == params.plaintextSize else {
                throw PrismCryptError.invalidCiphertextSize("decrypted \(written) bytes, expected \(params.plaintextSize)")
            }
        } catch {
            // Bad ciphertext won't get better by resuming: start over next time.
            try? FileManager.default.removeItem(at: partial)
            throw error
        }
        try await current(owner)
        try? FileManager.default.removeItem(at: target)
        try FileManager.default.moveItem(at: decrypting, to: target)
        try vault.protect(target)
        try? FileManager.default.removeItem(at: partial)
        try manifest.put(OfflineManifestEntry(mediaFileId: file.mediaFileId, sourceObjectId: params.sourceObjectId, bytes: Int64(params.plaintextSize)))
    }

    /// Appends ranged slices to `partial` from where it stopped, so a run cut short resumes.
    private func fetchCiphertext(_ url: URL, params: PrismDecryptionParams, partial: URL, owner: CarSession, stopReason: () -> String?) async throws {
        try FileManager.default.createDirectory(at: partialDir, withIntermediateDirectories: true)
        let total = Int64(params.ciphertextSize)
        if !FileManager.default.fileExists(atPath: partial.path) {
            FileManager.default.createFile(atPath: partial.path, contents: nil)
        }
        let handle = try FileHandle(forWritingTo: partial)
        defer { try? handle.close() }
        var have = Int64(try handle.seekToEnd())
        if have > total {
            try handle.truncate(atOffset: 0)
            have = 0
        }
        while have < total {
            if let reason = stopReason() { throw Stopped(reason: reason) }
            try await current(owner)
            let end = min(total, have + sliceBytes) - 1
            var req = URLRequest(url: url)
            req.setValue("bytes=\(have)-\(end)", forHTTPHeaderField: "Range")
            req.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
            req.timeoutInterval = 60
            let data: Data
            let response: URLResponse
            do {
                (data, response) = try await urlSession.prismData(for: req)
            } catch {
                throw TransientSyncError(message: (error as? LocalizedError)?.errorDescription ?? "the download was interrupted")
            }
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            switch status {
            case 206 where Int64(data.count) == end - have + 1:
                break
            case 200 where have == 0 && Int64(data.count) == total:
                break
            case 403, 500...:
                throw TransientSyncError(message: "storage answered \(status)")
            case 206, 200:
                throw TransientSyncError(message: "storage sent \(data.count) bytes for bytes \(have)-\(end)")
            default:
                throw PrismCryptError.io("storage answered \(status)")
            }
            try handle.write(contentsOf: data)
            have += Int64(data.count)
        }
        try handle.synchronize()
    }

    private func call(_ s: CarSession, method: String, url: URL, body: [String: Any]?) async throws -> Data {
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("Bearer \(s.accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        req.timeoutInterval = 30
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await urlSession.prismData(for: req)
        } catch {
            throw TransientSyncError(message: (error as? LocalizedError)?.errorDescription ?? "Prism is unreachable")
        }
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 { throw TransientSyncError(message: "Prism refused the background session") }
        if status >= 500 { throw TransientSyncError(message: "Prism answered \(status)") }
        guard (200 ..< 300).contains(status) else {
            let json = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any]) ?? [:]
            throw CarBrowseError.http(status: status, message: (json["message"] as? String) ?? "Prism answered \(status)")
        }
        return data
    }
}
