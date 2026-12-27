import Foundation
import Network
import XCTest

@testable import PrismNativeCore

/// Minimal ranged object store standing in for S3/MinIO presigned GETs. Records every Range header
/// so tests can prove the loopback decryptor only fetches the chunk-aligned bytes it needs.
final class FakeS3Server: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "fake-s3")
    private let lock = NSLock()
    private var objects: [String: (bytes: [UInt8], etag: String)] = [:]
    private var _requests: [(path: String, range: String?, authorized: Bool)] = []
    private(set) var port: UInt16 = 0

    var requests: [(path: String, range: String?, authorized: Bool)] { lock.sync { _requests } }

    init() throws {
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: .any)
        listener = try NWListener(using: params)
    }

    func put(_ path: String, _ bytes: [UInt8], etag: String = "original") { lock.sync { objects[path] = (bytes, etag) } }
    func remove(_ path: String) { lock.sync { objects[path] = nil } }

    func url(_ path: String) -> URL { URL(string: "http://127.0.0.1:\(port)\(path)?X-Amz-Signature=test")! }

    func start() throws {
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { state in
            if case .ready = state { ready.signal() }
        }
        listener.newConnectionHandler = { [weak self] c in
            guard let self else { return }
            c.start(queue: self.queue)
            self.serve(c, buffer: Data())
        }
        listener.start(queue: queue)
        guard ready.wait(timeout: .now() + 5) == .success, let p = listener.port?.rawValue else {
            throw PrismCryptError.io("fake S3 failed to start")
        }
        port = p
    }

    func stop() { listener.cancel() }

    private func serve(_ c: NWConnection, buffer: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] data, _, _, error in
            guard let self, error == nil, let data, !data.isEmpty else {
                c.cancel()
                return
            }
            var buf = buffer
            buf.append(data)
            guard let end = buf.range(of: Data("\r\n\r\n".utf8)),
                  let head = String(data: buf[buf.startIndex..<end.lowerBound], encoding: .utf8)
            else {
                self.serve(c, buffer: buf)
                return
            }
            let lines = head.components(separatedBy: "\r\n")
            let path = String(lines[0].split(separator: " ")[1].split(separator: "?")[0])
            let range = lines.dropFirst().first { $0.lowercased().hasPrefix("range:") }
                .map { String($0.dropFirst("range:".count)).trimmingCharacters(in: .whitespaces) }
            let stored = self.lock.sync {
                self._requests.append((path, range, lines.contains { $0.lowercased().hasPrefix("authorization:") }))
                return self.objects[path]
            }
            var response: Data
            if let (object, etag) = stored {
                if path != "/whole", let range, case .satisfiable(let s, let e, _) = parseByteRange(range, totalSize: UInt64(object.count)) {
                    let body = Array(object[Int(s)...Int(e)])
                    let length = path == "/extra" ? "" : "Content-Length: \(body.count)\r\n"
                    response = Data("HTTP/1.1 206 Partial Content\r\n\(length)ETag: \"\(etag)\"\r\nContent-Range: bytes \(s)-\(e)/\(object.count)\r\nConnection: close\r\n\r\n".utf8)
                    response.append(contentsOf: body)
                    if path == "/extra" { response.append(0) }
                } else {
                    response = Data("HTTP/1.1 200 OK\r\nContent-Length: \(object.count)\r\nConnection: close\r\n\r\n".utf8)
                    response.append(contentsOf: object)
                }
            } else {
                response = Data("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8)
            }
            c.send(content: response, completion: .contentProcessed { _ in c.cancel() })
        }
    }
}

final class LoopbackDecryptServerTests: XCTestCase {
    var s3: FakeS3Server!
    var vaultDir: URL!
    let session = URLSession(configuration: .ephemeral)

    override func setUpWithError() throws {
        s3 = try FakeS3Server()
        try s3.start()
        vaultDir = FileManager.default.temporaryDirectory.appendingPathComponent("prism-vault-\(UUID().uuidString)")
    }

    override func tearDownWithError() throws {
        s3.stop()
        try? FileManager.default.removeItem(at: vaultDir)
    }

    private func get(_ url: URL, range: String? = nil) async throws -> (Int, [String: String], [UInt8]) {
        var req = URLRequest(url: url)
        req.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        if let range { req.setValue(range, forHTTPHeaderField: "Range") }
        let (data, resp) = try await session.data(for: req)
        let http = resp as! HTTPURLResponse
        var headers: [String: String] = [:]
        for (k, v) in http.allHeaderFields { headers[String(describing: k).lowercased()] = String(describing: v) }
        return (http.statusCode, headers, [UInt8](data))
    }

    func testSimultaneousStartsShareOnePortAndRetireOldURLs() async throws {
        let server = LoopbackDecryptServer()
        defer { server.stop() }
        let ports = try await withThrowingTaskGroup(of: UInt16.self) { group in
            for _ in 0..<16 { group.addTask { try await server.start() } }
            var ports = Set<UInt16>()
            for try await port in group { ports.insert(port) }
            return ports
        }
        XCTAssertEqual(ports, [server.port])
        let vector = try XCTUnwrap(loadVectors().first { $0.name == "multi_chunk_partial_tail" })
        s3.put("/film", vector.ciphertext)
        let url = try server.register(presignedUrl: s3.url("/film"), params: vector.params, contentType: "video/mp4")
        let first = try await get(url, range: "bytes=0-15")
        XCTAssertEqual(first.2, Array(vector.plaintext.prefix(16)))
        server.stop()
        XCTAssertEqual(server.port, 0)
        let next = try await server.start()
        var old = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
        old.port = Int(next)
        let retired = try await get(try XCTUnwrap(old.url))
        XCTAssertEqual(retired.0, 404)
    }

    func testFailedRegistrationReleasesTheReader() throws {
        final class Reader: PlaintextRangeReader {
            func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8] { [42] }
        }
        let server = LoopbackDecryptServer()
        defer { server.stop() }
        weak var retained: Reader?
        do {
            let reader = Reader()
            retained = reader
            XCTAssertThrowsError(try server.register(reader: reader, size: 1, contentType: "audio/mpeg"))
        }
        XCTAssertNil(retained)
    }

    func testRawAudioRetriesOnlyTheDeniedWindowAndChecksTheOriginalFileAndOwner() async throws {
        let track = Array(UInt8(0)...31)
        s3.put("/old", track)
        s3.put("/new", track)
        let next = s3.url("/new")
        let link = S3PlaybackLink(url: s3.url("/old")) { (next, nil) }
        let owner = OwnerBox("main")
        let reader = try await RawS3RangeReader(link: link) { owner.value == "main" }
        let server = LoopbackDecryptServer(windowChunks: 1)
        try await server.start()
        defer { server.stop() }
        let url = try server.register(reader: reader, size: reader.size, contentType: "audio/mpeg", windowBytes: 8)
        s3.remove("/old")
        let (status, _, bytes) = try await get(url, range: "bytes=12-17")
        XCTAssertEqual(status, 206)
        XCTAssertEqual(bytes, Array(track[12...17]))
        XCTAssertEqual(s3.requests.map(\.range), ["bytes=0-0", "bytes=12-15", "bytes=12-15", "bytes=16-17"])
        XCTAssertEqual(s3.requests.map(\.path), ["/old", "/old", "/new", "/new"])
        XCTAssertFalse(s3.requests.contains(where: \.authorized))
        s3.put("/new", track + [32])
        let changedSize = try await get(url, range: "bytes=12-17")
        XCTAssertEqual(changedSize.0, 502)
        s3.put("/new", Array(track.reversed()), etag: "replacement")
        let replacement = try await get(url, range: "bytes=12-17")
        XCTAssertEqual(replacement.0, 502)
        owner.value = "other"
        let switched = try await get(url, range: "bytes=12-17")
        XCTAssertEqual(switched.0, 502)
        XCTAssertEqual(s3.requests.count, 6)
    }

    func testRawAudioRejectsFullResponsesAndStopsAfterOneRenewal() async throws {
        s3.put("/whole", [1, 2, 3])
        let denied = s3.url("/denied")
        for path in ["/whole", "/expired"] {
            let link = S3PlaybackLink(url: s3.url(path)) { (denied, nil) }
            do {
                _ = try await RawS3RangeReader(link: link) { true }
                XCTFail("invalid storage response accepted")
            } catch CarPlaybackError.cannotPlay {
                XCTAssertEqual(path, "/whole")
            } catch PrismCryptError.io {
                XCTAssertEqual(path, "/expired")
            }
        }
        XCTAssertEqual(s3.requests.map(\.path), ["/whole", "/expired", "/denied"])
    }

    func testCancelledReadDoesNotRenewOrStartAnotherRequest() async throws {
        let link = S3PlaybackLink(url: s3.url("/old")) {
            XCTFail("cancelled read renewed the link")
            throw CarPlaybackError.cannotPlay
        }
        let task = Task {
            try await link.fetch { _ -> Data? in
                withUnsafeCurrentTask { $0?.cancel() }
                return nil
            }
        }
        do {
            _ = try await task.value
            XCTFail("cancelled read succeeded")
        } catch is CancellationError {}
    }

    func testClosingDuringTheFirstReadDiscardsItsBytes() async throws {
        actor Reader: PlaintextRangeReader {
            let server = LoopbackDecryptServer()
            var url: URL?
            func open() async throws -> URL {
                try await server.start()
                let registered = try server.register(reader: self, size: 1, contentType: "audio/mpeg")
                url = registered
                return registered
            }
            func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8] {
                server.unregister(try XCTUnwrap(url))
                return [123]
            }
        }
        let reader = Reader()
        let url = try await reader.open()
        defer { reader.server.stop() }
        let (status, _, _) = try await get(url)
        XCTAssertEqual(status, 404)
    }

    func testUnsafeContentTypeFallsBackWithoutChangingTheRange() async throws {
        let vector = try XCTUnwrap(loadVectors().first { $0.name == "multi_chunk_partial_tail" })
        s3.put("/track", vector.ciphertext)
        let server = LoopbackDecryptServer(session: session)
        try await server.start()
        defer { server.stop() }
        let url = try server.register(presignedUrl: s3.url("/track"), params: vector.params,
                                      contentType: "audio/mpeg\r\nX-Extra: bad")
        let (status, headers, bytes) = try await get(url, range: "bytes=0-31")
        XCTAssertEqual(status, 206)
        XCTAssertEqual(headers["content-type"], "application/octet-stream")
        XCTAssertNil(headers["x-extra"])
        XCTAssertEqual(bytes, Array(vector.plaintext.prefix(32)))
    }

    func testServesDecryptedRangesFetchingOnlyAlignedCiphertext() async throws {
        let v = try loadVectors().first { $0.name == "multi_chunk_partial_tail" }!  // 5000 B, 1024 B chunks
        s3.put("/bucket/track.flac.enc", v.ciphertext)
        let server = LoopbackDecryptServer(session: session, windowChunks: 2)
        let port = try await server.start()
        defer { server.stop() }
        XCTAssertGreaterThan(port, 0)
        let url = try server.register(presignedUrl: s3.url("/bucket/track.flac.enc"), params: v.params, contentType: "audio/flac")
        XCTAssertEqual(url.host, "127.0.0.1")
        let plain = v.plaintext

        // Mid-file seek spanning chunks 0..2.
        let (status, headers, body) = try await get(url, range: "bytes=1000-2100")
        XCTAssertEqual(status, 206)
        XCTAssertEqual(headers["content-range"], "bytes 1000-2100/5000")
        XCTAssertEqual(headers["content-type"], "audio/flac")
        XCTAssertEqual(headers["accept-ranges"], "bytes")
        XCTAssertEqual(body, Array(plain[1000...2100]))
        // windowChunks=2 → window 1 covers chunks 0-1, window 2 covers chunk 2.
        let stride = 1024 + 16
        XCTAssertEqual(s3.requests.map(\.range), ["bytes=64-\(64 + 2 * stride - 1)", "bytes=\(64 + 2 * stride)-\(64 + 3 * stride - 1)"])

        // Tail suffix range touches only the final (partial) chunk.
        let before = s3.requests.count
        let (tailStatus, _, tail) = try await get(url, range: "bytes=-100")
        XCTAssertEqual(tailStatus, 206)
        XCTAssertEqual(tail, Array(plain[4900...]))
        XCTAssertEqual(s3.requests.count, before + 1)
        XCTAssertEqual(s3.requests.last?.range, "bytes=\(64 + 4 * stride)-\(v.ciphertext.count - 1)")

        // No Range header → full 200 body streamed across several windows.
        let (fullStatus, fullHeaders, full) = try await get(url)
        XCTAssertEqual(fullStatus, 200)
        XCTAssertEqual(fullHeaders["content-length"], "5000")
        XCTAssertEqual(full, plain)

        let (badStatus, badHeaders, _) = try await get(url, range: "bytes=6000-")
        XCTAssertEqual(badStatus, 416)
        XCTAssertEqual(badHeaders["content-range"], "bytes */5000")

        var unknown = URLComponents(url: url, resolvingAgainstBaseURL: false)!
        unknown.path = "/stream/deadbeef"
        let (notFound, _, _) = try await get(unknown.url!)
        XCTAssertEqual(notFound, 404)
    }

    func testEncryptedSeekRejectsLargeWholeResponsesAndChangedSizes() async throws {
        let v = try XCTUnwrap(loadVectors().first { $0.name == "default_chunk_two_chunks" })
        let plain = patternPlaintext(18 * Int(v.chunkSize))
        let encrypted = try PrismCrypt.encryptAll(fileKey: v.params.fileKey(), plaintext: plain)
        let params = PrismDecryptionParams(
            sourceObjectId: v.params.sourceObjectId, fileKeyBase64: v.keyB64, fileSaltBase64: v.saltB64,
            chunkSize: v.chunkSize, ciphertextSize: UInt64(encrypted.count), plaintextSize: UInt64(plain.count))
        let server = LoopbackDecryptServer(session: session)
        try await server.start()
        defer { server.stop() }
        for path in ["/whole", "/resized", "/extra", "/range"] {
            s3.put(path, path == "/resized" ? encrypted + [0] : encrypted)
            let url = try server.register(presignedUrl: s3.url(path), params: params, contentType: "video/mp4")
            let (status, _, body) = try await get(url, range: "bytes=-32")
            XCTAssertEqual(status, path == "/range" ? 206 : 502, path)
            if path == "/range" { XCTAssertEqual(body, Array(plain.suffix(32))) }
        }
        XCTAssertEqual(s3.requests.count, 4)

        // A small object still works on storage without byte ranges.
        s3.put("/whole", v.ciphertext)
        let url = try server.register(presignedUrl: s3.url("/whole"), params: v.params, contentType: "audio/mpeg")
        let (status, _, body) = try await get(url, range: "bytes=-32")
        XCTAssertEqual(status, 206)
        XCTAssertEqual(body, Array(v.plaintext.suffix(32)))
    }

    func testExpiredLinkIsReplacedOnceForAllRangesOfARegistration() async throws {
        let vector = try XCTUnwrap(loadVectors().first { $0.name == "odd_chunk_size" })
        s3.put("/fresh", vector.ciphertext)
        let server = LoopbackDecryptServer(session: session)
        try await server.start()
        defer { server.stop() }
        let fresh = s3.url("/fresh")
        let link = S3PlaybackLink(url: s3.url("/expired")) { (fresh, nil) }
        let url = try server.register(link: link, params: vector.params, contentType: "audio/mp4")
        for offset in [120, 1300] {
            let (status, _, body) = try await get(url, range: "bytes=\(offset)-\(offset + 63)")
            XCTAssertEqual(status, 206)
            XCTAssertEqual(body, Array(vector.plaintext[offset ..< offset + 64]))
        }
        XCTAssertEqual(s3.requests.map(\.path), ["/expired", "/fresh", "/fresh"])
        XCTAssertEqual(s3.requests[0].range, s3.requests[1].range)

        let denied = s3.url("/denied")
        let bad = S3PlaybackLink(url: s3.url("/old")) { (denied, nil) }
        let rejected = try server.register(link: bad, params: vector.params, contentType: "audio/mp4")
        let (status, _, body) = try await get(rejected, range: "bytes=0-63")
        XCTAssertEqual(status, 502)
        XCTAssertEqual(String(decoding: body, as: UTF8.self), "loopback read failed")
        XCTAssertEqual(s3.requests.dropFirst(3).map(\.path), ["/old", "/denied"])
    }

    func testDefaultChunkVectorAndUpstreamFailureSurfacesAs502() async throws {
        let v = try loadVectors().first { $0.name == "default_chunk_two_chunks" }!
        s3.put("/bucket/movie.mp4.enc", v.ciphertext)
        let server = LoopbackDecryptServer(session: session)
        try await server.start()
        defer { server.stop() }
        let url = try server.register(presignedUrl: s3.url("/bucket/movie.mp4.enc"), params: v.params, contentType: "video/mp4")
        let (status, _, body) = try await get(url, range: "bytes=65530-65545")
        XCTAssertEqual(status, 206)
        XCTAssertEqual(body, Array(v.plaintext[65530...65545]))

        // Wrong key → GCM auth fails before any 2xx status line is sent.
        let wrong = PrismDecryptionParams(
            sourceObjectId: v.params.sourceObjectId, fileKeyBase64: Data(repeating: 7, count: 32).base64EncodedString(),
            fileSaltBase64: v.saltB64, chunkSize: v.chunkSize, ciphertextSize: v.params.ciphertextSize,
            plaintextSize: v.params.plaintextSize)
        let badUrl = try server.register(presignedUrl: s3.url("/bucket/movie.mp4.enc"), params: wrong, contentType: "video/mp4")
        let (badStatus, _, _) = try await get(badUrl, range: "bytes=0-10")
        XCTAssertEqual(badStatus, 502)

        let missing = try server.register(presignedUrl: s3.url("/bucket/missing"), params: v.params, contentType: "video/mp4")
        let (missingStatus, _, _) = try await get(missing, range: "bytes=0-10")
        XCTAssertEqual(missingStatus, 502)
    }

    func testOfflineVaultDownloadsDecryptsAndServesWithoutS3() async throws {
        let v = try loadVectors().first { $0.name == "odd_chunk_size" }!
        s3.put("/bucket/book.epub.enc", v.ciphertext)
        let vault = OfflineVault(directory: vaultDir, session: session)
        XCTAssertNil(vault.existingCopy(for: v.params))

        let path = try await vault.download(presignedUrl: s3.url("/bucket/book.epub.enc"), params: v.params)
        XCTAssertEqual([UInt8](try Data(contentsOf: path)), v.plaintext)
        XCTAssertEqual(vault.existingCopy(for: v.params), path)
        XCTAssertEqual(try vault.usage().files, 1)
        XCTAssertEqual(try vault.usage().bytes, UInt64(v.plaintextSize))
        let excluded = try path.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup
        XCTAssertEqual(excluded, true)

        let server = LoopbackDecryptServer(session: session, vaultLookup: { vault.existingCopy(for: $0) })
        try await server.start()
        defer { server.stop() }
        let expired = S3PlaybackLink(url: s3.url("/bucket/book.epub.enc"), expiresAt: .distantPast) {
            XCTFail("vault hit must not renew a remote link")
            throw URLError(.notConnectedToInternet)
        }
        let url = try server.register(link: expired, params: v.params, contentType: "application/epub+zip")
        let s3Before = s3.requests.count
        let (status, _, body) = try await get(url, range: "bytes=100-2999")
        XCTAssertEqual(status, 206)
        XCTAssertEqual(body, Array(v.plaintext[100...]))
        XCTAssertEqual(s3.requests.count, s3Before, "vault hit must not touch S3")

        // Corrupted download is rejected and leaves no partial plaintext behind.
        var corrupted = v.ciphertext
        corrupted[corrupted.count / 2] ^= 0xFF
        s3.put("/bucket/corrupt.enc", corrupted)
        let other = PrismDecryptionParams(
            sourceObjectId: "corrupt-object", fileKeyBase64: v.keyB64, fileSaltBase64: v.saltB64, chunkSize: v.chunkSize,
            ciphertextSize: UInt64(corrupted.count), plaintextSize: UInt64(v.plaintextSize))
        do {
            try await vault.download(presignedUrl: s3.url("/bucket/corrupt.enc"), params: other)
            XCTFail("corrupted ciphertext must fail authentication")
        } catch {
            XCTAssertNil(vault.existingCopy(for: other))
        }
        XCTAssertEqual(try vault.usage().files, 1)

        XCTAssertEqual(try vault.wipe(), 1)
        XCTAssertEqual(try vault.usage().files, 0)
        XCTAssertNil(vault.existingCopy(for: v.params))
    }
}
