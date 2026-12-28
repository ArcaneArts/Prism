import Foundation
import Network

/// Something that can produce plaintext bytes `[start, endExclusive)` of a media object.
public protocol PlaintextRangeReader: Sendable {
    func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8]
}

public actor S3PlaybackLink {
    typealias SignedURL = (url: URL, expiresAt: Date?)
    private var current: SignedURL
    private let renew: (@Sendable () async throws -> SignedURL)?
    private var pending: Task<SignedURL, Error>?

    init(url: URL, expiresAt: Date? = nil, renew: (@Sendable () async throws -> SignedURL)? = nil) {
        current = (url, expiresAt)
        self.renew = renew
    }

    public func url(replacing rejected: URL? = nil) async throws -> URL {
        guard let renew else { return current.url }
        if let pending { return try await pending.value.url }
        let expiring = current.expiresAt.map { $0.timeIntervalSinceNow < 2 } ?? false
        guard rejected.map({ $0 == current.url }) ?? expiring else { return current.url }
        let task = Task { try await renew() }
        pending = task
        defer { pending = nil }
        current = try await task.value
        return current.url
    }

    nonisolated func fetch<Value>(_ read: (URL) async throws -> Value?) async throws -> Value {
        try Task.checkCancellation()
        let original = try await url()
        try Task.checkCancellation()
        if let value = try await read(original) { return value }
        try Task.checkCancellation()
        let replacement = try await url(replacing: original)
        try Task.checkCancellation()
        guard replacement != original, let value = try await read(replacement) else {
            throw PrismCryptError.io("Storage refused the playback link")
        }
        return value
    }
}

/// Fetches only the chunk-aligned ciphertext bytes from an S3 presigned URL and decrypts them
/// natively with CryptoKit. No plaintext or keys ever leave the device.
public struct EncryptedS3RangeReader: PlaintextRangeReader {
    let link: S3PlaybackLink
    public let params: PrismDecryptionParams
    let fileKey: PrismCryptFileKey
    let header: PrismCryptHeader
    let session: URLSession

    public init(presignedUrl: URL, params: PrismDecryptionParams, session: URLSession = .shared) throws {
        try self.init(link: S3PlaybackLink(url: presignedUrl), params: params, session: session)
    }

    init(link: S3PlaybackLink, params: PrismDecryptionParams, session: URLSession) throws {
        self.link = link
        self.params = params
        self.fileKey = try params.fileKey()
        self.header = fileKey.header()
        self.session = session
    }

    public func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8] {
        let plan = try PrismCrypt.planRange(
            plaintextStart: start, plaintextEnd: endExclusive, chunkSize: params.chunkSize,
            ciphertextSize: params.ciphertextSize)
        if plan.expectedPlaintextLength == 0 { return [] }
        let ciphertext: Data = try await link.fetch { url in
            let request = StorageRange(plan.ciphertextStart..<plan.ciphertextEnd, ciphertextSize: params.ciphertextSize)
            return try await request.load(url, configuration: session.configuration)?.bytes
        }
        return try PrismCrypt.decryptRange(fileKey: fileKey, header: header, plan: plan, ciphertextChunks: [UInt8](ciphertext))
    }
}

/// Serves plaintext slices of an already-decrypted offline vault file.
public struct PlaintextFileReader: PlaintextRangeReader {
    public let url: URL
    public init(url: URL) { self.url = url }

    public func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8] {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        try handle.seek(toOffset: start)
        let data = try handle.read(upToCount: Int(endExclusive - start)) ?? Data()
        guard UInt64(data.count) == endExclusive - start else {
            throw PrismCryptError.io("vault file shorter than expected")
        }
        return [UInt8](data)
    }
}

/// `127.0.0.1:<ephemeral>` HTTP/1.1 server that turns encrypted S3 objects into seekable plaintext
/// URLs for `<audio>`, `<video>`, AVPlayer and pdf.js (RFC 9110 `Range` → `206 Partial Content`).
/// Large responses are streamed window-by-window so a `bytes=0-` request for a multi-GB movie never
/// buffers more than `windowChunks` chunks in memory.
public final class LoopbackDecryptServer: @unchecked Sendable {
    /// One URL's bytes: how to read them, how many there are and the window size to read in.
    struct Registration {
        let reader: () throws -> PlaintextRangeReader
        let size: UInt64
        let windowBytes: UInt64
        let contentType: String

        init(reader: @escaping () throws -> PlaintextRangeReader, size: UInt64, windowBytes: UInt64, contentType: String) {
            self.reader = reader
            self.size = size
            self.windowBytes = windowBytes
            self.contentType = !contentType.isEmpty && contentType.utf8.allSatisfy { (32...126).contains($0) }
                ? contentType : "application/octet-stream"
        }
    }

    /// One file the page may send here, once.
    private struct Receiver {
        let file: URL
        let size: UInt64
        let done: @Sendable () throws -> Void
    }

    private let queue = DispatchQueue(label: "art.arcane.prism.loopback")
    private let lock = NSLock()
    private var listener: NWListener?
    private var registrations: [String: Registration] = [:]
    private var receivers: [String: Receiver] = [:]
    private let session: URLSession
    private let windowChunks: UInt64
    private let vaultLookup: @Sendable (PrismDecryptionParams) -> URL?
    private var waiting: [CheckedContinuation<UInt16, Error>] = []
    private var boundPort: UInt16 = 0
    public var port: UInt16 { lock.sync { boundPort } }

    public init(
        session: URLSession = .shared,
        windowChunks: UInt64 = 16,
        vaultLookup: @escaping @Sendable (PrismDecryptionParams) -> URL? = { _ in nil }
    ) {
        self.session = session
        self.windowChunks = max(1, windowChunks)
        self.vaultLookup = vaultLookup
    }

    deinit { stop() }

    /// Starts listening (idempotent) and returns the bound loopback port.
    @discardableResult
    public func start() async throws -> UInt16 {
        try await withCheckedThrowingContinuation { reply in
            lock.sync {
                if boundPort != 0 { return reply.resume(returning: boundPort) }
                do {
                    if listener == nil { try listen() }
                    waiting.append(reply)
                } catch {
                    reply.resume(throwing: error)
                }
            }
        }
    }

    // Called with the lock held. Playback and upload requests can arrive together.
    private func listen() throws {
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: .any)
        params.allowLocalEndpointReuse = true
        let listener = try NWListener(using: params)
        listener.newConnectionHandler = { [weak self] connection in
            guard let self else {
                connection.cancel()
                return
            }
            connection.start(queue: self.queue)
            Task { await self.handle(connection) }
        }
        listener.stateUpdateHandler = { [weak self, weak listener] state in
            guard let self, let listener else { return }
            self.lock.sync {
                // A stop followed by a restart can leave callbacks from the old port.
                guard self.listener === listener else { return }
                switch state {
                case .ready:
                    guard let port = listener.port?.rawValue, port != 0 else {
                        return self.close(PrismCryptError.io("loopback listener has no port"))
                    }
                    self.boundPort = port
                    for reply in self.waiting { reply.resume(returning: port) }
                    self.waiting.removeAll()
                case .failed(let error):
                    self.close(error)
                case .cancelled:
                    self.close(PrismCryptError.io("loopback listener cancelled"))
                default:
                    break
                }
            }
        }
        self.listener = listener
        listener.start(queue: queue)
    }

    public func stop() {
        lock.sync { close(PrismCryptError.io("loopback listener cancelled")) }
    }

    private func close(_ error: Error) {
        listener?.cancel()
        listener = nil
        registrations.removeAll()
        receivers.removeAll()
        boundPort = 0
        for reply in waiting { reply.resume(throwing: error) }
        waiting.removeAll()
    }

    /// Registers an encrypted S3 object and returns `http://127.0.0.1:<port>/stream/<token>`.
    public func register(presignedUrl: URL, params: PrismDecryptionParams, contentType: String) throws -> URL {
        try register(link: S3PlaybackLink(url: presignedUrl), params: params, contentType: contentType)
    }

    func register(link: S3PlaybackLink, params: PrismDecryptionParams, contentType: String) throws -> URL {
        let remote = try EncryptedS3RangeReader(link: link, params: params, session: session)
        let vaultLookup = self.vaultLookup
        return try add(Registration(
            reader: {
                if let vaultFile = vaultLookup(params) { return PlaintextFileReader(url: vaultFile) }
                return remote
            },
            size: params.plaintextSize,
            windowBytes: UInt64(params.chunkSize),
            contentType: contentType
        ))
    }

    /// Registers any byte source (a worker stream read with a fresh token per range, say).
    public func register(reader: PlaintextRangeReader, size: UInt64, contentType: String, windowBytes: UInt64 = 1 << 20) throws -> URL {
        try add(Registration(reader: { reader }, size: size, windowBytes: max(1, windowBytes), contentType: contentType))
    }

    /// Returns a URL that takes one `PUT` of exactly `size` bytes, writes it to `file` and calls `done`.
    /// The page can hand over a file of any size this way without holding it in memory.
    public func receive(into file: URL, size: UInt64, done: @escaping @Sendable () throws -> Void) throws -> URL {
        try url("upload") { receivers[$0] = Receiver(file: file, size: size, done: done) }
    }

    public func unregister(_ url: URL) {
        lock.sync {
            if url.host == "127.0.0.1", url.port == Int(boundPort) {
                registrations[url.lastPathComponent] = nil
                receivers[url.lastPathComponent] = nil
            }
        }
    }

    private func add(_ reg: Registration) throws -> URL {
        try url("stream") { registrations[$0] = reg }
    }

    private func url(_ kind: String, register: (String) -> Void) throws -> URL {
        var raw = [UInt8](repeating: 0, count: 16)
        var rng = SystemRandomNumberGenerator()
        for i in raw.indices { raw[i] = UInt8.random(in: 0...255, using: &rng) }
        let token = raw.map { String(format: "%02x", $0) }.joined()
        return try lock.sync {
            guard boundPort != 0, let url = URL(string: "http://127.0.0.1:\(boundPort)/\(kind)/\(token)") else {
                throw PrismCryptError.io("loopback server is not running")
            }
            register(token)
            return url
        }
    }

    // MARK: - HTTP handling

    struct Request {
        let method: String
        let path: String
        let headers: [String: String]
        /// What arrived with the headers.
        let body: Data
    }

    private func handle(_ connection: NWConnection) async {
        defer { connection.cancel() }
        guard let request = await readRequest(connection) else { return }
        do {
            try await route(request, connection)
        } catch {
            // Connection-level failure mid-response: closing the socket is all we can do.
        }
    }

    private func route(_ request: Request, _ connection: NWConnection) async throws {
        if request.method == "OPTIONS" {
            try await sendHead(connection, status: 204, reason: "No Content", headers: [:])
            return
        }
        if request.method == "PUT" { return try await take(request, connection) }
        guard request.method == "GET" || request.method == "HEAD" else {
            try await sendText(connection, status: 405, reason: "Method Not Allowed", body: "method not allowed")
            return
        }
        let parts = request.path.split(separator: "?", maxSplits: 1)[0].split(separator: "/")
        guard parts.count == 2, parts[0] == "stream" else {
            try await sendText(connection, status: 404, reason: "Not Found", body: "not found")
            return
        }
        let token = String(parts[1])
        guard let reg = lock.sync({ registrations[token] }) else {
            try await sendText(connection, status: 404, reason: "Not Found", body: "unknown loopback stream token")
            return
        }
        let total = reg.size
        switch parseByteRange(request.headers["range"], totalSize: total) {
        case .notSatisfiable:
            try await sendHead(
                connection, status: 416, reason: "Range Not Satisfiable",
                headers: ["Content-Range": "bytes */\(total)", "Content-Length": "0"])
        case .empty:
            try await sendHead(
                connection, status: 200, reason: "OK",
                headers: ["Content-Type": reg.contentType, "Content-Length": "0", "Accept-Ranges": "bytes"])
        case .satisfiable(let start, let end, let partial):
            let reader = try reg.reader()
            // Fetch + decrypt the first window before committing to a 2xx status line, so S3/auth
            // failures surface as a clean 502 instead of a truncated body.
            let firstEnd = windowEnd(after: start, end: end, chunkSize: reg.windowBytes)
            let firstWindow: [UInt8]
            do {
                firstWindow = try await reader.read(start: start, endExclusive: firstEnd + 1)
            } catch {
                try await sendText(connection, status: 502, reason: "Bad Gateway", body: "loopback read failed")
                return
            }
            guard lock.sync({ registrations[token] != nil }) else {
                try await sendText(connection, status: 404, reason: "Not Found", body: "unknown loopback stream token")
                return
            }
            var headers = [
                "Content-Type": reg.contentType,
                "Content-Length": String(end - start + 1),
                "Accept-Ranges": "bytes",
            ]
            if partial { headers["Content-Range"] = "bytes \(start)-\(end)/\(total)" }
            try await sendHead(
                connection, status: partial ? 206 : 200, reason: partial ? "Partial Content" : "OK", headers: headers)
            if request.method == "HEAD" || !lock.sync({ registrations[token] != nil }) { return }
            try await send(connection, Data(firstWindow))
            var pos = firstEnd + 1
            while pos <= end {
                guard lock.sync({ registrations[token] != nil }) else { return }
                let wEnd = windowEnd(after: pos, end: end, chunkSize: reg.windowBytes)
                let bytes = try await reader.read(start: pos, endExclusive: wEnd + 1)
                guard lock.sync({ registrations[token] != nil }) else { return }
                try await send(connection, Data(bytes))
                pos = wEnd + 1
            }
        }
    }

    private func take(_ request: Request, _ connection: NWConnection) async throws {
        let parts = request.path.split(separator: "?", maxSplits: 1)[0].split(separator: "/")
        guard parts.count == 2, parts[0] == "upload",
              let receiver = lock.sync({ receivers.removeValue(forKey: String(parts[1])) }) else {
            return try await refuseUpload(connection, status: 404, reason: "Not Found", body: "unknown upload token")
        }
        guard request.headers["content-length"].flatMap(UInt64.init) == receiver.size else {
            return try await refuseUpload(connection, status: 400, reason: "Bad Request", body: "unexpected size")
        }
        do {
            FileManager.default.createFile(atPath: receiver.file.path, contents: nil)
            let out = try FileHandle(forWritingTo: receiver.file)
            defer { try? out.close() }
            var left = receiver.size
            var chunk = request.body
            while true {
                guard UInt64(chunk.count) <= left else { throw PrismCryptError.io("too many bytes") }
                try out.write(contentsOf: chunk)
                left -= UInt64(chunk.count)
                if left == 0 { break }
                chunk = try await receive(connection, atMost: 1 << 20)
                if chunk.isEmpty { throw PrismCryptError.io("the page stopped sending") }
            }
            try receiver.done()
        } catch {
            try? FileManager.default.removeItem(at: receiver.file)
            return try await refuseUpload(connection, status: 507, reason: "Insufficient Storage", body: "couldn't keep the file: \(error)")
        }
        try await sendHead(connection, status: 204, reason: "No Content", headers: [:])
    }

    private func refuseUpload(_ connection: NWConnection, status: Int, reason: String, body: String) async throws {
        try await sendText(connection, status: status, reason: reason, body: body)
        // Closing with unread PUT bytes can reset TCP before the page sees the refusal.
        // Finish our side first, then discard in-flight bytes until the sender stops.
        try await send(connection, nil, context: .finalMessage)
        queue.asyncAfter(deadline: .now() + 1) { [weak connection] in connection?.cancel() }
        while !(try await receive(connection)).isEmpty {}
    }

    /// Inclusive end of the streaming window that starts at `pos`, aligned to chunk boundaries.
    func windowEnd(after pos: UInt64, end: UInt64, chunkSize: UInt64) -> UInt64 {
        let boundary = (pos / chunkSize + windowChunks) * chunkSize - 1
        return min(end, boundary)
    }

    private func readRequest(_ connection: NWConnection) async -> Request? {
        var buffer = Data()
        let terminator = Data("\r\n\r\n".utf8)
        while buffer.range(of: terminator) == nil {
            guard buffer.count < 32 * 1024, let chunk = try? await receive(connection) else { return nil }
            if chunk.isEmpty { return nil }
            buffer.append(chunk)
        }
        guard let headEnd = buffer.range(of: terminator),
              let head = String(data: buffer[buffer.startIndex..<headEnd.lowerBound], encoding: .utf8)
        else { return nil }
        let lines = head.components(separatedBy: "\r\n")
        let requestLine = lines[0].split(separator: " ")
        guard requestLine.count >= 2 else { return nil }
        var headers: [String: String] = [:]
        for line in lines.dropFirst() {
            guard let colon = line.firstIndex(of: ":") else { continue }
            let name = line[line.startIndex..<colon].trimmingCharacters(in: .whitespaces).lowercased()
            headers[name] = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
        }
        return Request(
            method: String(requestLine[0]).uppercased(), path: String(requestLine[1]), headers: headers,
            body: Data(buffer[headEnd.upperBound...]))
    }

    private func receive(_ connection: NWConnection, atMost: Int = 65_536) async throws -> Data {
        try await withCheckedThrowingContinuation { cont in
            connection.receive(minimumIncompleteLength: 1, maximumLength: atMost) { data, _, isComplete, error in
                if let error {
                    cont.resume(throwing: error)
                } else if let data, !data.isEmpty {
                    cont.resume(returning: data)
                } else {
                    cont.resume(returning: Data())
                    _ = isComplete
                }
            }
        }
    }

    private func send(_ connection: NWConnection, _ data: Data?, context: NWConnection.ContentContext = .defaultMessage) async throws {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            connection.send(content: data, contentContext: context, completion: .contentProcessed { error in
                if let error { cont.resume(throwing: error) } else { cont.resume() }
            })
        }
    }

    private func sendHead(_ connection: NWConnection, status: Int, reason: String, headers: [String: String]) async throws {
        var lines = ["HTTP/1.1 \(status) \(reason)"]
        var all = headers
        all["Access-Control-Allow-Origin"] = "*"
        all["Access-Control-Allow-Methods"] = "GET, HEAD, PUT, OPTIONS"
        all["Access-Control-Allow-Headers"] = "Range, Content-Type"
        all["Access-Control-Expose-Headers"] = "Content-Range, Content-Length, Accept-Ranges"
        all["Cache-Control"] = "no-store"
        all["Connection"] = "close"
        for (k, v) in all.sorted(by: { $0.key < $1.key }) { lines.append("\(k): \(v)") }
        try await send(connection, Data((lines.joined(separator: "\r\n") + "\r\n\r\n").utf8))
    }

    private func sendText(_ connection: NWConnection, status: Int, reason: String, body: String) async throws {
        let bytes = Data(body.utf8)
        try await sendHead(
            connection, status: status, reason: reason,
            headers: ["Content-Type": "text/plain; charset=utf-8", "Content-Length": String(bytes.count)])
        try await send(connection, bytes)
    }
}

extension NSLock {
    /// `withLock` equivalent that is available on iOS 14 / macOS 12.
    @discardableResult
    func sync<T>(_ body: () throws -> T) rethrows -> T {
        lock()
        defer { unlock() }
        return try body()
    }
}
