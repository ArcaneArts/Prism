import Foundation
@testable import PrismNativeCore
import XCTest

/// A stand-in worker for car playback: refresh rotation, logout, playback sessions, a ranged
/// worker stream that only takes the current token, and progress reports.
final class StubWorkerProtocol: URLProtocol {
    struct Seen { let method: String; let path: String; let auth: String?; let range: String?; let body: [String: Any] }

    nonisolated(unsafe) static var refreshToken = "r0"
    nonisolated(unsafe) static var accessToken = "a0"
    nonisolated(unsafe) static var rotations = 0
    nonisolated(unsafe) static var seen: [Seen] = []
    /// No signal: every request fails without an answer.
    nonisolated(unsafe) static var offline = false
    /// What progress reports get back.
    nonisolated(unsafe) static var progressStatus = 200
    nonisolated(unsafe) static var renewalStatus = 200
    nonisolated(unsafe) static var renewedObject = "obj-1"
    static let encryptedId = "9ee03775-d7ba-4bc8-822b-fec48617e722"
    static let renewPath = "/api/v1/playback/session/\(encryptedId)/renew"
    static let media: [UInt8] = (0 ..< 300_000).map { UInt8(($0 * 31) % 251) }
    static let conversion = "/api/v1/transcode/00257b0e-940d-4dd0-a2f8-8c415d081cdc"
    static let lock = NSLock()

    private static func decryption(_ object: String) -> [String: Any] {
        [
            "source_object_id": object, "cipher_suite": "aes256_gcm_v1", "chunk_size_bytes": 1_048_576,
            "plaintext_size_bytes": 10, "ciphertext_size_bytes": 74,
            "file_salt_b64": "AAAAAAAAAAAAAAAAAAAAAA==", "file_key_b64": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        ]
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    private func body() -> [String: Any] {
        var data = request.httpBody ?? Data()
        if data.isEmpty, let stream = request.httpBodyStream {
            stream.open()
            var buf = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let n = stream.read(&buf, maxLength: buf.count)
                if n <= 0 { break }
                data.append(buf, count: n)
            }
            stream.close()
        }
        return ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any]) ?? [:]
    }

    override func startLoading() {
        if Self.lock.withLock({ Self.offline }) {
            client?.urlProtocol(self, didFailWithError: URLError(.notConnectedToInternet))
            return
        }
        let path = request.url!.path
        let method = request.httpMethod ?? "GET"
        let auth = request.value(forHTTPHeaderField: "Authorization")
        let range = request.value(forHTTPHeaderField: "Range")
        let json = body()
        let (code, headers, payload): (Int, [String: String], Data) = Self.lock.withLock {
            Self.seen.append(Seen(method: method, path: path, auth: auth, range: range, body: json))
            func reply(_ code: Int, _ obj: [String: Any]) -> (Int, [String: String], Data) {
                (code, ["Content-Type": "application/json"], try! JSONSerialization.data(withJSONObject: obj))
            }
            if method == "POST", path == "/api/v1/auth/refresh" {
                guard json["refresh_token"] as? String == Self.refreshToken else { return reply(401, ["message": "invalid refresh token"]) }
                Self.rotations += 1
                Self.refreshToken = "r\(Self.rotations)"
                Self.accessToken = "a\(Self.rotations)"
                return reply(200, ["access_token": Self.accessToken, "refresh_token": Self.refreshToken, "expires_in_secs": 900])
            }
            if method == "POST", path == "/api/v1/auth/logout" { return (204, [:], Data()) }
            guard auth == "Bearer \(Self.accessToken)" else { return reply(401, ["message": "invalid token"]) }
            if method == "POST", path == Self.renewPath {
                return reply(Self.renewalStatus, [
                    "session_id": Self.encryptedId, "stream_url": "https://bucket.example/obj?sig=2",
                    "decryption": Self.decryption(Self.renewedObject), "expires_at": "2099-01-01T00:00:00Z",
                ])
            }
            if method == "DELETE", path.hasSuffix(Self.conversion) { return (204, [:], Data()) }
            if method == "POST", path.hasSuffix("/api/v1/playback/session") {
                var res: [String: Any] = ["session_id": "s1", "duration_ms": 180_000, "subtitles": [Any]()]
                switch json["item_id"] as? String {
                case "local":
                    res.merge(["media_file_id": "f-local", "delivery": "worker_stream", "stream_url": "/api/v1/stream/f-local"]) { $1 }
                case "encrypted", "legacy-encrypted":
                    if json["item_id"] as? String == "encrypted" { res["content_type"] = "audio/mp4" }
                    res.merge([
                        "media_file_id": "f-enc", "delivery": "s3_direct", "stream_url": "https://bucket.example/obj?sig=1",
                        "session_id": Self.encryptedId, "decryption": Self.decryption("obj-1"),
                    ]) { $1 }
                case "plain-s3":
                    res.merge(["media_file_id": "f-s3", "delivery": "s3_direct", "stream_url": "https://bucket.example/plain?sig=1", "decryption": NSNull()]) { $1 }
                default:
                    let link = "\(Self.conversion)/native/a_B-7/index.m3u8"
                    res["session_id"] = String(Self.conversion.split(separator: "/").last!)
                    res["delivery"] = "worker_hls"
                    res["media_file_id"] = "f-hls"
                    res["stream_url"] = Self.conversion + "/index.m3u8"
                    res["stream_start_ms"] = 7_500
                    switch json["item_id"] as? String {
                    case "converted": res["native_hls_url"] = link
                    case "foreign": res["native_hls_url"] = "https://other.example" + link
                    case "another-session": res["native_hls_url"] = "/api/v1/transcode/\(UUID())/native/a_B-7/index.m3u8"
                    case "traversal": res["native_hls_url"] = link.replacingOccurrences(of: "a_B-7", with: "%2e%2e")
                    case "query": res["native_hls_url"] = link + "?extra=true"
                    default: break
                    }
                }
                return reply(200, res)
            }
            if method == "GET", path == "/api/v1/stream/f-local", let range {
                let bounds = range.replacingOccurrences(of: "bytes=", with: "").split(separator: "-").map { Int($0)! }
                let last = min(bounds[1], Self.media.count - 1)
                return (206, ["Content-Range": "bytes \(bounds[0])-\(last)/\(Self.media.count)"], Data(Self.media[bounds[0] ... last]))
            }
            if method == "PUT", path.hasPrefix("/api/v1/progress/") { return reply(Self.progressStatus, [:]) }
            return reply(404, ["message": "no route"])
        }
        let resp = HTTPURLResponse(url: request.url!, statusCode: code, httpVersion: "HTTP/1.1", headerFields: headers)!
        client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: payload)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

final class MemoryCarStore: CarCredentialStore, @unchecked Sendable {
    private let lock = NSLock()
    private var value: CarCredentials?
    init(_ value: CarCredentials? = nil) { self.value = value }
    func load() -> CarCredentials? { lock.withLock { value } }
    func save(_ credentials: CarCredentials?) { lock.withLock { value = credentials } }
}

final class TestClock: @unchecked Sendable {
    private let lock = NSLock()
    private var now = Date(timeIntervalSince1970: 1_000_000)
    func advance(_ secs: TimeInterval) { lock.withLock { now = now.addingTimeInterval(secs) } }
    var read: @Sendable () -> Date { { [self] in lock.withLock { now } } }
}

final class RecordingLoopback: CarLoopback, @unchecked Sendable {
    func unregister(_ url: URL) {}
    var encrypted: [(URL, PrismDecryptionParams, String)] = []
    var link: S3PlaybackLink?
    func registerEncrypted(link: S3PlaybackLink, params: PrismDecryptionParams, contentType: String) async throws -> URL {
        self.link = link
        let url = try await link.url()
        encrypted.append((url, params, contentType))
        return URL(string: "http://127.0.0.1:1/stream/enc")!
    }
    func registerReader(_ reader: PlaintextRangeReader, size: UInt64, contentType: String) async throws -> URL {
        URL(string: "http://127.0.0.1:1/stream/reader")!
    }
}

final class CarPlaybackTests: XCTestCase {
    let base = "http://192.168.1.4:8420/"
    var urlSession: URLSession!

    override func setUp() {
        StubWorkerProtocol.lock.withLock {
            StubWorkerProtocol.refreshToken = "r0"
            StubWorkerProtocol.accessToken = "a0"
            StubWorkerProtocol.rotations = 0
            StubWorkerProtocol.seen = []
            StubWorkerProtocol.offline = false
            StubWorkerProtocol.progressStatus = 200
            StubWorkerProtocol.renewalStatus = 200
            StubWorkerProtocol.renewedObject = "obj-1"
        }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubWorkerProtocol.self]
        urlSession = URLSession(configuration: config)
    }

    func creds(_ refresh: String = "r0", key: String = "home|user|main") -> CarCredentials {
        CarCredentials(baseURL: base, refreshToken: refresh, deviceId: "phone-1", linkKey: key)
    }

    func seen(_ path: String) -> [StubWorkerProtocol.Seen] {
        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.seen.filter { $0.path == path } }
    }

    func testCredentialsRoundTripThroughJSON() throws {
        let c = creds()
        XCTAssertEqual(try JSONDecoder().decode(CarCredentials.self, from: JSONEncoder().encode(c)), c)
    }

    func testRefreshesWhenNeededAndSavesEachRotation() async throws {
        let store = MemoryCarStore()
        let clock = TestClock()
        let auth = CarAuth(store: store, urlSession: urlSession, clock: clock.read)
        let none = try await auth.session()
        XCTAssertNil(none, "nothing linked yet")

        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        let first = try await auth.session()
        XCTAssertEqual(first?.accessToken, "a0")
        XCTAssertEqual(first?.deviceId, "phone-1")

        clock.advance(850) // inside the one-minute margin
        let second = try await auth.session()
        XCTAssertEqual(second?.accessToken, "a1")
        XCTAssertEqual(store.load()?.refreshToken, "r1")

        // Overlapping callers share one refresh: a rotated token is never presented twice.
        clock.advance(900)
        async let x = auth.session()
        async let y = auth.session()
        let (sx, sy) = try await (x, y)
        XCTAssertEqual(sx?.accessToken, "a2")
        XCTAssertEqual(sy?.accessToken, "a2")
        XCTAssertEqual(StubWorkerProtocol.rotations, 2)

        // Signed out elsewhere: the next refresh is refused and the car forgets the session.
        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.refreshToken = "revoked" }
        clock.advance(900)
        let gone = try await auth.session()
        XCTAssertNil(gone)
        XCTAssertNil(store.load())
    }

    func testLinkingAgainSignsOutThePreviousSessionAndSignOutForgets() async throws {
        let store = MemoryCarStore()
        let auth = CarAuth(store: store, urlSession: urlSession, clock: TestClock().read)
        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        await auth.link(creds("r-new", key: "home|user|kid"), accessToken: "a-new", expiresInSecs: 900)
        XCTAssertEqual(seen("/api/v1/auth/logout").map(\.auth), ["Bearer a0"])
        let key = await auth.linkKey()
        XCTAssertEqual(key, "home|user|kid")

        await auth.signOut()
        XCTAssertEqual(seen("/api/v1/auth/logout").map(\.auth), ["Bearer a0", "Bearer a-new"])
        XCTAssertNil(store.load())
    }

    func testWorkerStreamPlaysThroughTheLoopbackWithAFreshTokenPerRange() async throws {
        let clock = TestClock()
        let auth = CarAuth(store: MemoryCarStore(), urlSession: urlSession, clock: clock.read)
        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        let server = LoopbackDecryptServer()
        defer { server.stop() }
        let client = CarPlaybackClient(session: { try await auth.session() }, loopback: server, urlSession: urlSession)

        let source = try await client.open(itemId: "local", startPositionMs: 5_000)
        XCTAssertEqual(source.delivery, "worker_stream")
        XCTAssertEqual(source.durationMs, 180_000)
        XCTAssertEqual(source.url.host, "127.0.0.1")
        let request = seen("/api/v1/playback/session").first!
        XCTAssertEqual(request.body["start_position_ms"] as? Int, 5_000)
        XCTAssertEqual((request.body["capabilities"] as? [String: Any])?["supports_s3_direct_decrypt"] as? Bool, true)

        let head = try await get(source.url, range: "bytes=0-99")
        XCTAssertEqual(head.status, 206)
        XCTAssertEqual(head.bytes, Array(StubWorkerProtocol.media[0 ..< 100]))

        // The access token expires mid-drive; the next range refreshes it.
        clock.advance(3_600)
        let tail = try await get(source.url, range: "bytes=200000-")
        XCTAssertEqual(tail.status, 206)
        XCTAssertEqual(tail.bytes, Array(StubWorkerProtocol.media[200_000...]))
        XCTAssertEqual(Set(seen("/api/v1/stream/f-local").compactMap(\.auth)), ["Bearer a0", "Bearer a1"])
        await client.close(source)
        let retired = try await get(source.url, range: "bytes=0-99")
        XCTAssertEqual(retired.status, 404)
    }

    func testEncryptedS3GoesToTheDecryptorAndSignInIsRequired() async throws {
        let auth = CarAuth(store: MemoryCarStore(), urlSession: urlSession, clock: TestClock().read)
        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        let loopback = RecordingLoopback()
        let client = CarPlaybackClient(session: { try await auth.session() }, loopback: loopback, urlSession: urlSession)

        let enc = try await client.open(itemId: "encrypted", startPositionMs: nil)
        XCTAssertEqual(enc.url.absoluteString, "http://127.0.0.1:1/stream/enc")
        XCTAssertEqual(loopback.encrypted.first?.0.absoluteString, "https://bucket.example/obj?sig=1")
        XCTAssertEqual(loopback.encrypted.first?.1.sourceObjectId, "obj-1")
        XCTAssertEqual(loopback.encrypted.first?.2, "audio/mp4")
        _ = try await client.open(itemId: "legacy-encrypted", startPositionMs: nil)
        XCTAssertEqual(loopback.encrypted.last?.2, "application/octet-stream")
        let plain = try await client.open(itemId: "plain-s3", startPositionMs: nil)
        XCTAssertEqual(plain.url.absoluteString, "https://bucket.example/plain?sig=1")
        let signedOut = CarPlaybackClient(session: { nil }, loopback: loopback, urlSession: urlSession)
        do {
            _ = try await signedOut.open(itemId: "local", startPositionMs: nil)
            XCTFail("no session")
        } catch let e as CarBrowseError {
            XCTAssertEqual(e, .notSignedIn)
        }
    }

    func testEncryptedRangesShareOneRenewalAndCannotFollowAnotherProfile() async throws {
        let clock = TestClock()
        let auth = CarAuth(store: MemoryCarStore(), urlSession: urlSession, clock: clock.read)
        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        let loopback = RecordingLoopback()
        let client = CarPlaybackClient(session: { try await auth.session() }, loopback: loopback,
                                       urlSession: urlSession, owner: { await auth.linkKey() })
        let source = try await client.open(itemId: "encrypted", startPositionMs: nil)
        let link = try XCTUnwrap(loopback.link)
        let first = try await link.url()
        clock.advance(3600)
        async let firstRange = link.url(replacing: first)
        async let secondRange = link.url(replacing: first)
        let (fresh, shared) = try await (firstRange, secondRange)
        XCTAssertEqual(fresh.absoluteString, "https://bucket.example/obj?sig=2")
        XCTAssertEqual(shared, fresh)
        XCTAssertEqual(seen(StubWorkerProtocol.renewPath).map(\.auth), ["Bearer a1"])
        await auth.link(creds(key: "home|user|kids"), accessToken: "a1", expiresInSecs: 900)
        do {
            _ = try await link.url(replacing: fresh)
            XCTFail("renewed across profiles")
        } catch let error as CarBrowseError {
            XCTAssertEqual(error, .notSignedIn)
        }
        XCTAssertEqual(seen(StubWorkerProtocol.renewPath).count, 1)
        await client.close(source)
    }

    func testRenewalRejectsDeniedAccessAndReplacedObjects() async throws {
        let session = CarSession(baseURL: URL(string: base)!, accessToken: "a0", deviceId: nil)
        let loopback = RecordingLoopback()
        let client = CarPlaybackClient(session: { session }, loopback: loopback, urlSession: urlSession)
        let source = try await client.open(itemId: "encrypted", startPositionMs: nil)
        let link = try XCTUnwrap(loopback.link)
        let first = try await link.url()
        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.renewalStatus = 403 }
        do {
            _ = try await link.url(replacing: first)
            XCTFail("accepted a denied renewal")
        } catch CarBrowseError.http(status: 403, message: _) {}
        StubWorkerProtocol.lock.withLock {
            StubWorkerProtocol.renewalStatus = 200
            StubWorkerProtocol.renewedObject = "another-file"
        }
        do {
            _ = try await link.url(replacing: first)
            XCTFail("changed objects under the same player URL")
        } catch CarPlaybackError.cannotPlay {}
        XCTAssertEqual(seen(StubWorkerProtocol.renewPath).count, 2)
        await client.close(source)
    }

    func testConversionUsesOnlyItsNativeLinkAndReleasesWithFreshCredentials() async throws {
        let clock = TestClock()
        let auth = CarAuth(store: MemoryCarStore(), urlSession: urlSession, clock: clock.read)
        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        let client = CarPlaybackClient(session: { try await auth.session() }, loopback: RecordingLoopback(), urlSession: urlSession)
        let source = try await client.open(itemId: "converted", startPositionMs: 7_500)
        XCTAssertEqual(source.streamStartMs, 7_500)
        XCTAssertEqual(source.durationMs, 180_000)
        XCTAssertEqual(source.url.absoluteString, base.dropLast() + StubWorkerProtocol.conversion + "/native/a_B-7/index.m3u8")
        clock.advance(3_600)
        await client.close(source)
        let deletes = seen(StubWorkerProtocol.conversion)
        XCTAssertEqual(deletes.map(\.method), ["DELETE"])
        XCTAssertEqual(deletes.compactMap(\.auth), ["Bearer a1"])
    }

    func testConversionPreservesWorkerMountAndRejectsUnscopedLinks() async throws {
        let mounted = CarSession(baseURL: URL(string: base + "prism/")!, accessToken: "a0", deviceId: nil)
        let client = CarPlaybackClient(session: { mounted }, loopback: RecordingLoopback(), urlSession: urlSession)
        let source = try await client.open(itemId: "converted", startPositionMs: nil)
        XCTAssertEqual(source.url.path, "/prism" + StubWorkerProtocol.conversion + "/native/a_B-7/index.m3u8")
        await client.close(source)
        for invalid in ["missing", "foreign", "another-session", "traversal", "query"] {
            do {
                _ = try await client.open(itemId: invalid, startPositionMs: nil)
                XCTFail("accepted \(invalid) native link")
            } catch let error as CarPlaybackError {
                XCTAssertEqual(error, .missingNativeLink)
            }
        }
        XCTAssertEqual(seen("/prism" + StubWorkerProtocol.conversion).map(\.method), Array(repeating: "DELETE", count: 6))
        let other = CarSession(baseURL: URL(string: "https://other.example/")!, accessToken: "a0", deviceId: nil)
        let switched = CarPlaybackClient(session: { other }, loopback: RecordingLoopback(), urlSession: urlSession)
        await switched.close(source)
        XCTAssertTrue(seen(StubWorkerProtocol.conversion).isEmpty)
        XCTAssertEqual(seen("/prism" + StubWorkerProtocol.conversion).count, 6)
    }

    @MainActor
    func testStopDuringOpenRetiresLateConversionWithoutInstallingIt() async throws {
        let session = CarSession(baseURL: URL(string: base)!, accessToken: "a0", deviceId: nil)
        let entered = expectation(description: "opening")
        entered.assertForOverFulfill = false
        var unlock: AsyncStream<Void>.Continuation!
        let gate = AsyncStream<Void> { unlock = $0 }
        let client = CarPlaybackClient(session: {
            entered.fulfill()
            for await _ in gate {}
            return session
        }, loopback: RecordingLoopback(), urlSession: urlSession)
        let audio = CarAudioPlayer(client: client)
        audio.onPositioned = { XCTFail("stopped item installed") }
        audio.onError = { _ in XCTFail("unexpected late error") }
        audio.load(itemId: "converted", startPositionMs: nil)
        await fulfillment(of: [entered], timeout: 3)
        let stopped = audio.stop()
        unlock.finish()
        await stopped.value
        XCTAssertNil(audio.source)
        XCTAssertNil(audio.player.currentItem)
        XCTAssertEqual(seen(StubWorkerProtocol.conversion).map(\.method), ["DELETE"])
    }

    func testProgressReportsMatchTheWebPlayer() async throws {
        let auth = CarAuth(store: MemoryCarStore(), urlSession: urlSession, clock: TestClock().read)
        await auth.link(creds(), accessToken: "a0", expiresInSecs: 900)
        let client = CarPlaybackClient(session: { try await auth.session() }, loopback: RecordingLoopback(), urlSession: urlSession)
        try await client.reportProgress(itemId: "book-1", positionMs: 45_000, durationMs: 180_000, playbackRate: 1.25, completed: false)
        try await client.reportProgress(itemId: "book-1", positionMs: 180_000, durationMs: 180_000, playbackRate: 1, completed: true)
        let puts = seen("/api/v1/progress/book-1")
        XCTAssertEqual(puts.count, 2)
        XCTAssertEqual(puts[0].method, "PUT")
        XCTAssertEqual(puts[0].body["position_ms"] as? Int, 45_000)
        XCTAssertEqual(puts[0].body["percent_complete"] as? Double ?? 0, 0.25, accuracy: 1e-9)
        XCTAssertEqual(puts[0].body["playback_rate"] as? Double ?? 0, 1.25, accuracy: 1e-9)
        XCTAssertEqual(puts[0].body["completed"] as? Bool, false)
        XCTAssertEqual(puts[1].body["percent_complete"] as? Double ?? 0, 1, accuracy: 1e-9)
        XCTAssertEqual(puts[1].body["completed"] as? Bool, true)
    }

    func testProgressClockReportsEveryTenSecondsAndOnEveryChange() {
        var c = CarProgressClock(interval: 10)
        let t0 = Date(timeIntervalSince1970: 0)
        XCTAssertTrue(c.shouldReport(now: t0, playing: true, force: false))
        XCTAssertFalse(c.shouldReport(now: t0 + 5, playing: true, force: false))
        XCTAssertTrue(c.shouldReport(now: t0 + 10, playing: true, force: false))
        XCTAssertFalse(c.shouldReport(now: t0 + 25, playing: false, force: false))
        XCTAssertTrue(c.shouldReport(now: t0 + 25.001, playing: false, force: true), "a pause, skip or seek reports at once")
        XCTAssertFalse(c.shouldReport(now: t0 + 30, playing: true, force: false))
    }

    private func get(_ url: URL, range: String) async throws -> (status: Int, bytes: [UInt8]) {
        var req = URLRequest(url: url)
        req.setValue(range, forHTTPHeaderField: "Range")
        let (data, response) = try await URLSession(configuration: .ephemeral).prismData(for: req)
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, [UInt8](data))
    }
}
