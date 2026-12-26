import Foundation

/// Uploads that go on without the web page. The page reserves an upload with the worker and hands the
/// file over (`LoopbackDecryptServer.receive`). `UploadEngine` then sends the parts and finishes it,
/// also in the background and after the app was closed. Foundation only, so `swift test` drives it.

/// One upload the page handed over.
public struct OutgoingUpload: Codable, Equatable, Sendable {
    public struct Receipt: Codable, Equatable, Sendable {
        let partNumber: Int
        let etag: String
    }

    public let uploadId: String
    public let baseURL: URL
    /// The login and profile that reserved it. No other session may send it.
    public let linkKey: String
    public let name: String
    public let size: UInt64
    public let partBytes: UInt64
    /// Parts go to storage with signed links. Otherwise the worker takes them in order.
    public let directS3: Bool
    /// Seals the file for encrypted storage.
    public let sealing: Sealing?
    public internal(set) var receipts: [Receipt] = []
    public internal(set) var sent: UInt64 = 0
    public internal(set) var finished = false
    /// Why it was refused. It stays until someone retries or removes it.
    public internal(set) var refusal: String?

    public struct Sealing: Codable, Equatable, Sendable {
        public let key: String
        public let salt: String
        public let chunkSize: UInt32

        public init(key: String, salt: String, chunkSize: UInt32) {
            self.key = key
            self.salt = salt
            self.chunkSize = chunkSize
        }
    }

    public init(
        uploadId: String, baseURL: URL, linkKey: String, name: String, size: UInt64, partBytes: UInt64,
        directS3: Bool, sealing: Sealing? = nil
    ) throws {
        guard UUID(uuidString: uploadId) != nil, partBytes > 0 else { throw PrismCryptError.io("invalid upload") }
        self.uploadId = uploadId
        self.baseURL = baseURL
        self.linkKey = linkKey
        self.name = name
        self.size = size
        self.partBytes = partBytes
        self.directS3 = directS3
        self.sealing = sealing
    }

    /// Bytes that go over the network.
    public var total: UInt64 {
        sealing.map { PrismCrypt.ciphertextSize(forPlaintext: size, chunkSize: $0.chunkSize) } ?? size
    }
}

/// The files waiting to be sent and how far each one got, in a folder of their own.
public final class UploadOutbox: @unchecked Sendable {
    private let directory: URL
    private let lock = NSLock()

    public init(directory: URL) {
        self.directory = directory
    }

    public func list() -> [OutgoingUpload] {
        lock.sync {
            let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
            return names.filter { $0.hasSuffix(".json") }.sorted()
                .compactMap { try? JSONDecoder().decode(OutgoingUpload.self, from: Data(contentsOf: directory.appendingPathComponent($0))) }
        }
    }

    public func file(_ uploadId: String) -> URL {
        directory.appendingPathComponent(uploadId.lowercased() + ".bin")
    }

    /// Where the page's copy of the file arrives. `add` makes it an upload.
    public func incoming(_ upload: OutgoingUpload) throws -> URL {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        return file(upload.uploadId).appendingPathExtension("part")
    }

    /// The whole file has arrived.
    public func add(_ upload: OutgoingUpload) throws {
        let target = file(upload.uploadId)
        try? FileManager.default.removeItem(at: target)
        try FileManager.default.moveItem(at: incoming(upload), to: target)
        try OfflineVault(directory: directory).protect(target)
        try lock.sync { try write(upload) }
    }

    /// Saves progress. False if the upload was removed meanwhile.
    func update(_ upload: OutgoingUpload) throws -> Bool {
        try lock.sync {
            guard FileManager.default.fileExists(atPath: record(upload.uploadId).path) else { return false }
            try write(upload)
            return true
        }
    }

    public func retry(_ uploadId: String) throws {
        guard var upload = list().first(where: { $0.uploadId.lowercased() == uploadId.lowercased() }) else { return }
        upload.refusal = nil
        _ = try update(upload)
    }

    public func remove(_ uploadId: String) {
        lock.sync {
            for url in [record(uploadId), file(uploadId), file(uploadId).appendingPathExtension("part")] {
                try? FileManager.default.removeItem(at: url)
            }
        }
    }

    /// Call when the app starts: drops files the page never finished handing over, and uploads
    /// without progress for two days. The worker gives those up after one.
    public func sweep(now: Date = Date()) {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
        for name in names where name.hasSuffix(".part") {
            try? FileManager.default.removeItem(at: directory.appendingPathComponent(name))
        }
        for upload in list() {
            let changed = (try? FileManager.default.attributesOfItem(atPath: record(upload.uploadId).path)[.modificationDate]) as? Date
            if let changed, now.timeIntervalSince(changed) > 2 * 24 * 3600 { remove(upload.uploadId) }
        }
    }

    public func wipe() {
        lock.sync { try? FileManager.default.removeItem(at: directory) }
    }

    private func record(_ uploadId: String) -> URL {
        directory.appendingPathComponent(uploadId.lowercased() + ".json")
    }

    private func write(_ upload: OutgoingUpload) throws {
        let url = record(upload.uploadId)
        try JSONEncoder().encode(upload).write(to: url, options: .atomic)
        try OfflineVault(directory: directory).protect(url)
    }
}

/// Sends what the outbox holds, one file after the other.
public final class UploadEngine: @unchecked Sendable {
    public enum Outcome: Equatable, Sendable {
        case idle
        /// Something is left that only needs a connection, the right login or more time.
        case again
    }

    private struct Refused: Error { let message: String }
    private struct Removed: Error {}
    private struct Stopped: Error {}

    private let outbox: UploadOutbox
    private let session: OfflineSyncEngine.SessionProvider
    private let urlSession: URLSession

    public init(outbox: UploadOutbox, session: @escaping OfflineSyncEngine.SessionProvider, urlSession: URLSession = .shared) {
        self.outbox = outbox
        self.session = session
        self.urlSession = urlSession
    }

    /// `shouldStop` is asked before every request. `onChange` hears about every part and result.
    public func run(
        shouldStop: @escaping @Sendable () -> Bool = { false },
        onChange: @escaping @Sendable (OutgoingUpload) -> Void = { _ in }
    ) async -> Outcome {
        var again = false
        for upload in outbox.list() where !upload.finished && upload.refusal == nil {
            var current = upload
            do {
                try await send(&current, shouldStop: shouldStop, onChange: onChange)
                current.finished = true
                try? FileManager.default.removeItem(at: outbox.file(upload.uploadId))
                if try outbox.update(current) { onChange(current) }
            } catch is Removed {
                continue
            } catch is Stopped {
                return .again
            } catch let refused as Refused {
                current.refusal = refused.message
                if (try? outbox.update(current)) == true { onChange(current) }
            } catch {
                again = true
            }
        }
        return again ? .again : .idle
    }

    private func send(
        _ upload: inout OutgoingUpload, shouldStop: () -> Bool, onChange: (OutgoingUpload) -> Void
    ) async throws {
        func save() throws {
            guard try outbox.update(upload) else { throw Removed() }
            onChange(upload)
        }
        let file: FileHandle
        do {
            file = try FileHandle(forReadingFrom: outbox.file(upload.uploadId))
        } catch {
            throw Refused(message: "This file is gone from the device. Add it again.")
        }
        defer { try? file.close() }
        let total = upload.total
        if upload.directS3 {
            // Storage takes an empty file as one empty part.
            let count = max(1, Int((total + upload.partBytes - 1) / upload.partBytes))
            while upload.receipts.count < count {
                if shouldStop() { throw Stopped() }
                let number = upload.receipts.count + 1
                let start = UInt64(number - 1) * upload.partBytes
                let end = min(total, start + upload.partBytes)
                let part = try bytes(of: upload, from: file, start: start, end: end)
                upload.receipts.append(.init(partNumber: number, etag: try await store(part, number: number, of: upload)))
                upload.sent = end
                try save()
            }
        } else if upload.sent < total || total == 0 {
            // The worker knows what arrived, also when its last answer got lost.
            upload.sent = try await offset(of: upload)
            while upload.sent < total {
                if shouldStop() { throw Stopped() }
                let end = min(total, upload.sent + upload.partBytes)
                let part = try bytes(of: upload, from: file, start: upload.sent, end: end)
                let (_, response) = try await call(upload, "PATCH", "", body: part, headers: [
                    "Upload-Offset": String(upload.sent), "Content-Type": "application/octet-stream",
                ])
                guard let next = Self.offset(response), next > upload.sent else {
                    throw TransientSyncError(message: "Prism didn't confirm the part")
                }
                upload.sent = next
                try save()
            }
        }
        if shouldStop() { throw Stopped() }
        let body: [String: Any] = [
            "parts": upload.receipts.map { ["part_number": $0.partNumber, "etag": $0.etag] as [String: Any] },
            "expected_blake3": NSNull(),
        ]
        // Prism answers a repeated request the same way, so a lost answer does no harm.
        _ = try await call(upload, "POST", "/complete", body: JSONSerialization.data(withJSONObject: body), headers: [
            "Content-Type": "application/json",
        ], timeout: 600)
    }

    /// The bytes `[start, end)` that go over the network, sealed if the storage is encrypted.
    private func bytes(of upload: OutgoingUpload, from file: FileHandle, start: UInt64, end: UInt64) throws -> Data {
        func plain(_ from: UInt64, _ to: UInt64) throws -> Data {
            guard to > from else { return Data() }
            try file.seek(toOffset: from)
            let data = try file.read(upToCount: Int(to - from)) ?? Data()
            guard UInt64(data.count) == to - from else {
                throw Refused(message: "This file changed or can't be read anymore. Add it again.")
            }
            return data
        }
        guard let sealing = upload.sealing else { return try plain(start, end) }
        let key = try PrismCryptFileKey(keyBase64: sealing.key, saltBase64: sealing.salt, chunkSize: sealing.chunkSize)
        let header = key.header()
        let head = UInt64(PrismCrypt.headerLength), chunk = UInt64(sealing.chunkSize)
        let sealed = chunk + UInt64(PrismCrypt.tagLength)
        var out = Data()
        if start < head { out.append(contentsOf: header.raw[Int(start) ..< Int(min(end, head))]) }
        guard end > head else { return out }
        let from = max(start, head) - head
        let first = from / sealed
        let last = (end - head - 1) / sealed
        var part = Data()
        for index in first ... last {
            let at = index * chunk
            let piece = try plain(at, min(upload.size, at + chunk))
            part.append(contentsOf: try PrismCrypt.encryptChunk(
                fileKey: key, header: header, chunkIndex: index, isFinal: at + chunk >= upload.size, plaintext: [UInt8](piece)))
        }
        let skip = Int(from - first * sealed)
        out.append(part[skip ..< skip + Int(end - head - from)])
        return out
    }

    private func store(_ part: Data, number: Int, of upload: OutgoingUpload) async throws -> String {
        // A link can run out before it is used.
        for attempt in 0 ... 1 {
            let (data, _) = try await call(upload, "GET", "/parts/\(number)/presign")
            guard let url = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["url"].flatMap({ $0 as? String })
                .flatMap(URL.init(string:)) else { throw TransientSyncError(message: "Prism returned no storage link") }
            var request = URLRequest(url: url, timeoutInterval: 300)
            request.httpMethod = "PUT"
            let (body, response) = try await perform(request, sending: part)
            switch response.statusCode {
            case 200 ..< 300:
                guard let etag = response.value(forHTTPHeaderField: "ETag") else {
                    throw Refused(message: "Storage didn't return a receipt.")
                }
                return etag.replacingOccurrences(of: "\"", with: "")
            case 403 where attempt == 0:
                continue
            case 400 where String(decoding: body, as: UTF8.self).contains("RequestTimeout"), 408, 429, 500...:
                throw TransientSyncError(message: "storage answered \(response.statusCode)")
            default:
                throw Refused(message: "Storage refused part \(number) (\(response.statusCode)).")
            }
        }
        throw Refused(message: "Storage refused part \(number) (403).")
    }

    private func offset(of upload: OutgoingUpload) async throws -> UInt64 {
        let (_, response) = try await call(upload, "HEAD", "")
        guard let offset = Self.offset(response) else { throw TransientSyncError(message: "Prism returned no offset") }
        return offset
    }

    private static func offset(_ response: HTTPURLResponse) -> UInt64? {
        response.value(forHTTPHeaderField: "Upload-Offset").flatMap(UInt64.init)
    }

    private func call(
        _ upload: OutgoingUpload, _ method: String, _ path: String, body: Data? = nil, headers: [String: String] = [:],
        timeout: TimeInterval = 120
    ) async throws -> (Data, HTTPURLResponse) {
        guard let session = try await session(), session.baseURL == upload.baseURL, session.linkKey == upload.linkKey else {
            throw TransientSyncError(message: "Another login is active")
        }
        let url = upload.baseURL.appendingPathComponent("api/v1/uploads/\(upload.uploadId)\(path)")
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalAndRemoteCacheData, timeoutInterval: timeout)
        request.httpMethod = method
        request.setValue("Bearer \(session.accessToken)", forHTTPHeaderField: "Authorization")
        for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
        let (data, response) = try await perform(request, sending: body)
        switch response.statusCode {
        case 200 ..< 300:
            return (data, response)
        case 507:
            throw Refused(message: "The destination is full. Free some space, then retry.")
        case 401, 408, 429, 500...:
            throw TransientSyncError(message: "Prism answered \(response.statusCode)")
        case 409 where method == "PATCH":
            // The last part arrived and its answer didn't. The next run asks where to go on.
            throw TransientSyncError(message: "Prism expects another part")
        default:
            let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            throw Refused(message: json?["message"] as? String ?? "Prism refused the upload (\(response.statusCode)).")
        }
    }

    private func perform(_ request: URLRequest, sending body: Data?) async throws -> (Data, HTTPURLResponse) {
        var request = request
        request.httpBody = body
        do {
            let (data, response) = try await urlSession.prismData(for: request)
            guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
            return (data, http)
        } catch {
            throw TransientSyncError(message: error.localizedDescription)
        }
    }
}
