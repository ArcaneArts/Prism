import Foundation
import Network
import XCTest
@testable import PrismNativeCore
@testable import PrismTVCore

final class PrismTVCoreTests: XCTestCase {
    func testNativeHlsKeepsTheWorkerPrefixAndDoesNotSendAccountCredentials() async throws {
        let session = try JSONDecoder().decode(TVPlaybackSession.self, from: Data("""
        {"session_id":"job","media_file_id":"file","delivery":"worker_hls","markers":[],
         "stream_url":"/api/v1/transcode/job/index.m3u8",
         "native_hls_url":"/api/v1/transcode/job/native/link/index.m3u8"}
        """.utf8))
        let base = try XCTUnwrap(URL(string: "https://worker.example/prefix/"))
        let resolved = try await PrismTVPlaybackResolver.resolvePlayableURL(
            session: session, baseURL: base, accessToken: "account", loopback: LoopbackDecryptServer()
        )
        XCTAssertEqual(resolved.absoluteString, "https://worker.example/prefix/api/v1/transcode/job/native/link/index.m3u8")
        let segment = URL(string: "seg_00000.m4s", relativeTo: resolved)
        XCTAssertEqual(segment?.absoluteString, "https://worker.example/prefix/api/v1/transcode/job/native/link/seg_00000.m4s")
    }

    func testSkipMarkerSelectionRespectsPriorityAndEndGuard() {
        let markers = [
            TVMarker(markerType: "intro", startMs: 1_000, endMs: 10_000, source: "manual"),
            TVMarker(markerType: "credits", startMs: 50_000, endMs: 60_000, source: "manual"),
        ]
        XCTAssertNil(PrismTVPlaybackResolver.activeSkipMarker(markers: markers, positionMs: 500))
        XCTAssertEqual(PrismTVPlaybackResolver.activeSkipMarker(markers: markers, positionMs: 2_500)?.buttonLabel, "Skip Intro")
        // Inside the 750ms end guard -> hides button.
        XCTAssertNil(PrismTVPlaybackResolver.activeSkipMarker(markers: markers, positionMs: 9_500))
        XCTAssertEqual(PrismTVPlaybackResolver.activeSkipMarker(markers: markers, positionMs: 52_000)?.buttonLabel, "Skip Credits")
    }

    func testEncryptedS3SessionResolvesThroughLoopbackDecryptServer() async throws {
        // Encrypt a synthetic MP4 payload with PrismCrypt and serve it over a local HTTP Range stub,
        // then verify PrismTVPlaybackResolver + LoopbackDecryptServer serves decrypted 206 ranges!
        var keyBytes = [UInt8](repeating: 0, count: 32)
        var saltBytes = [UInt8](repeating: 0, count: 32)
        for i in 0..<32 {
            keyBytes[i] = UInt8((i * 7 + 3) & 0xff)
            saltBytes[i] = UInt8((i * 13 + 11) & 0xff)
        }
        let chunkSize: UInt32 = 4096
        let fileKey = try PrismCryptFileKey(
            keyBase64: Data(keyBytes).base64EncodedString(),
            saltBase64: Data(saltBytes).base64EncodedString(),
            chunkSize: chunkSize
        )
        let plaintext = [UInt8]((0..<10_000).map { UInt8($0 % 251) })
        let ciphertext = try PrismCrypt.encryptAll(fileKey: fileKey, plaintext: plaintext)

        let origin = try RangeOriginStub(bytes: ciphertext)
        let originPort = try await origin.start()
        defer { origin.stop() }

        let loopback = LoopbackDecryptServer()
        defer { loopback.stop() }

        let session = TVPlaybackSession(
            sessionId: UUID().uuidString,
            mediaFileId: UUID().uuidString,
            delivery: "s3_direct",
            streamUrl: "http://127.0.0.1:\(originPort)/obj.enc",
            nativeStreamUrl: nil,
            nativeHlsUrl: nil,
            streamStartMs: nil,
            decryption: TVS3Decryption(
                sourceObjectId: UUID().uuidString,
                cipherSuite: "aes256_gcm_v1",
                chunkSizeBytes: chunkSize,
                plaintextSizeBytes: UInt64(plaintext.count),
                ciphertextSizeBytes: UInt64(ciphertext.count),
                fileSaltB64: Data(saltBytes).base64EncodedString(),
                fileKeyB64: Data(keyBytes).base64EncodedString()
            ),
            durationMs: 12_000,
            markers: []
        )

        let resolved = try await PrismTVPlaybackResolver.resolvePlayableURL(
            session: session,
            baseURL: URL(string: "http://127.0.0.1:8420")!,
            accessToken: "tok",
            loopback: loopback
        )
        XCTAssertTrue(resolved.absoluteString.hasPrefix("http://127.0.0.1:\(loopback.port)/stream/"))

        var req = URLRequest(url: resolved)
        req.setValue("bytes=4000-5099", forHTTPHeaderField: "Range")
        let (slice, resp) = try await URLSession.shared.data(for: req)
        XCTAssertEqual((resp as? HTTPURLResponse)?.statusCode, 206)
        XCTAssertEqual([UInt8](slice), Array(plaintext[4000...5099]))
    }

    func testWorkerFilesPreferTheLinkThatOutlivesTheToken() async throws {
        func resolved(_ link: String?) async throws -> String {
            let session = TVPlaybackSession(
                sessionId: "play", mediaFileId: "file", delivery: "worker_stream",
                streamUrl: "/api/v1/stream/file", nativeStreamUrl: link, nativeHlsUrl: nil,
                streamStartMs: nil, decryption: nil, durationMs: 12_000, markers: []
            )
            return try await PrismTVPlaybackResolver.resolvePlayableURL(
                session: session, baseURL: URL(string: "http://127.0.0.1:8420")!, accessToken: "tok",
                loopback: LoopbackDecryptServer()
            ).absoluteString
        }
        let link = try await resolved("/api/v1/stream/play/native/private_-9")
        XCTAssertEqual(link, "http://127.0.0.1:8420/api/v1/stream/play/native/private_-9")
        // A worker from before the link existed still needs the token.
        let older = try await resolved(nil)
        XCTAssertEqual(older, "http://127.0.0.1:8420/api/v1/stream/file?token=tok")
    }

    func testLiveWorkerSmokeWhenConfigured() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let workerURLString = env["PRISM_TV_WORKER_URL"],
              let adminToken = env["PRISM_TV_ADMIN_TOKEN"],
              let baseURL = URL(string: workerURLString)
        else {
            return
        }

        let client = PrismTVClient(baseURL: baseURL)
        let info = try await client.serverInfo()
        XCTAssertTrue(info.initialized)

        // Device-code sign-in flow against the live temp worker.
        let started = try await client.startDeviceCode(deviceId: "apple-tv-smoke", deviceName: "Living Room Apple TV")
        let firstPoll = try await client.pollDeviceCode(started.deviceCode)
        XCTAssertEqual(firstPoll.status, .pending)

        // Approve the user code using the admin bearer token.
        var approveReq = URLRequest(url: URL(string: "\(workerURLString)/api/v1/auth/device/approve")!)
        approveReq.httpMethod = "POST"
        approveReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
        approveReq.setValue("Bearer \(adminToken)", forHTTPHeaderField: "Authorization")
        approveReq.httpBody = try JSONSerialization.data(withJSONObject: [
            "user_code": started.userCode,
            "approve": true,
        ])
        let (_, approveResp) = try await URLSession.shared.data(for: approveReq)
        XCTAssertEqual((approveResp as? HTTPURLResponse)?.statusCode, 204)

        try await Task.sleep(nanoseconds: 900_000_000)
        let approved = try await client.pollDeviceCode(started.deviceCode)
        XCTAssertEqual(approved.status, .approved)
        let auth = try XCTUnwrap(approved.auth)
        client.accessToken = auth.accessToken

        // Load Home rows + movie detail + playback session + progress heartbeat from the temp worker.
        let home = try await client.watchHome()
        XCTAssertFalse(home.recentMovies.isEmpty, "expected seeded movie on Home")
        let movie = home.recentMovies[0]
        let detail = try await client.itemDetail(id: movie.id)
        XCTAssertEqual(detail.summary.title, movie.title)

        let playback = try await client.createPlaybackSession(itemId: movie.id)
        let loopback = LoopbackDecryptServer()
        defer { loopback.stop() }
        let streamURL = try await PrismTVPlaybackResolver.resolvePlayableURL(
            session: playback,
            baseURL: baseURL,
            accessToken: client.accessToken,
            loopback: loopback
        )
        var mediaReq = URLRequest(url: streamURL)
        mediaReq.setValue("bytes=0-31", forHTTPHeaderField: "Range")
        let (chunk, mediaResp) = try await URLSession.shared.data(for: mediaReq)
        XCTAssertEqual((mediaResp as? HTTPURLResponse)?.statusCode, 206)
        XCTAssertEqual(chunk.count, 32)

        try await client.updateProgress(itemId: movie.id, positionMs: 5_000, durationMs: 12_000)
        let afterDetail = try await client.itemDetail(id: movie.id)
        XCTAssertEqual(afterDetail.summary.progress?.positionMs, 5_000)
    }
}

/// Minimal loopback HTTP Range server for testing `EncryptedS3RangeReader` + `LoopbackDecryptServer` on tvOS/macOS.
final class RangeOriginStub: @unchecked Sendable {
    private let bytes: [UInt8]
    private let queue = DispatchQueue(label: "art.arcane.prism.tv.testorigin")
    private var listener: NWListener?

    init(bytes: [UInt8]) throws {
        self.bytes = bytes
    }

    func start() async throws -> UInt16 {
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: .ipv4(.loopback), port: .any)
        let l = try NWListener(using: params)
        self.listener = l
        l.newConnectionHandler = { [bytes, queue] conn in
            conn.start(queue: queue)
            conn.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
                let text = String(data: data ?? Data(), encoding: .utf8) ?? ""
                var start = 0
                var end = max(0, bytes.count - 1)
                var partial = false
                for line in text.components(separatedBy: "\r\n") where line.lowercased().hasPrefix("range: bytes=") {
                    let spec = line.dropFirst("range: bytes=".count)
                    let parts = spec.split(separator: "-")
                    if parts.count == 2, let s = Int(parts[0]), let e = Int(parts[1]) {
                        start = s
                        end = min(bytes.count - 1, e)
                        partial = true
                    }
                }
                let slice = Data(bytes[start...end])
                let head = partial
                    ? "HTTP/1.1 206 Partial Content\r\nContent-Length: \(slice.count)\r\nContent-Range: bytes \(start)-\(end)/\(bytes.count)\r\nConnection: close\r\n\r\n"
                    : "HTTP/1.1 200 OK\r\nContent-Length: \(slice.count)\r\nConnection: close\r\n\r\n"
                var payload = Data(head.utf8)
                payload.append(slice)
                conn.send(content: payload, completion: .contentProcessed { _ in conn.cancel() })
            }
        }
        return try await withCheckedThrowingContinuation { cont in
            l.stateUpdateHandler = { state in
                if case .ready = state {
                    l.stateUpdateHandler = nil
                    cont.resume(returning: l.port?.rawValue ?? 0)
                } else if case .failed(let err) = state {
                    l.stateUpdateHandler = nil
                    cont.resume(throwing: err)
                }
            }
            l.start(queue: queue)
        }
    }

    func stop() {
        listener?.cancel()
        listener = nil
    }
}
