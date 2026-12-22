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
    private var objects: [String: [UInt8]] = [:]
    private var _requests: [(path: String, range: String?)] = []
    private(set) var port: UInt16 = 0

    var requests: [(path: String, range: String?)] { lock.sync { _requests } }

    init() throws {
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: .any)
        listener = try NWListener(using: params)
    }

    func put(_ path: String, _ bytes: [UInt8]) { lock.sync { objects[path] = bytes } }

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
            let object = self.lock.sync { () -> [UInt8]? in
                self._requests.append((path, range))
                return self.objects[path]
            }
            var response: Data
            if let object {
                if let range, case .satisfiable(let s, let e, _) = parseByteRange(range, totalSize: UInt64(object.count)) {
                    let body = Array(object[Int(s)...Int(e)])
                    response = Data("HTTP/1.1 206 Partial Content\r\nContent-Length: \(body.count)\r\nContent-Range: bytes \(s)-\(e)/\(object.count)\r\nConnection: close\r\n\r\n".utf8)
                    response.append(contentsOf: body)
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
