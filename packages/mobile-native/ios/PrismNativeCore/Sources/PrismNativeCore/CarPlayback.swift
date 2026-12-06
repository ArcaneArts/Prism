import Foundation

/// CarPlay playback with the app closed: the car's own worker session, playback sessions turned
/// into URLs AVPlayer can open, and progress reports. Foundation only, so `swift test` covers it
/// on macOS; the AVPlayer and CarPlay templates live in the plugin target.

/// The car's companion session (`POST /api/v1/auth/companion`), as kept in the Keychain.
public struct CarCredentials: Codable, Equatable, Sendable {
    public let baseURL: String
    public let refreshToken: String
    public let deviceId: String?
    /// `baseUrl|userId|profile`: tells the web layer whether this still matches who's signed in.
    public let linkKey: String

    public init(baseURL: String, refreshToken: String, deviceId: String?, linkKey: String) {
        self.baseURL = baseURL
        self.refreshToken = refreshToken
        self.deviceId = deviceId
        self.linkKey = linkKey
    }

    func with(refreshToken: String) -> CarCredentials {
        CarCredentials(baseURL: baseURL, refreshToken: refreshToken, deviceId: deviceId, linkKey: linkKey)
    }
}

/// Where the credentials live: the Keychain in the app, memory in tests.
public protocol CarCredentialStore: Sendable {
    func load() -> CarCredentials?
    func save(_ credentials: CarCredentials?)
}

/// Hands out a fresh access token for the car's session. Refresh tokens rotate (and a replayed one
/// signs the whole session out), so refreshes never overlap and each rotation is saved before the
/// new token is used.
public actor CarAuth {
    private let store: CarCredentialStore
    private let urlSession: URLSession
    private let clock: @Sendable () -> Date
    private var accessToken: String?
    private var expiresAt = Date.distantPast
    private var refreshing: Task<CarSession?, Error>?

    public init(store: CarCredentialStore, urlSession: URLSession = .shared, clock: @escaping @Sendable () -> Date = { Date() }) {
        self.store = store
        self.urlSession = urlSession
        self.clock = clock
    }

    public func linkKey() -> String? { store.load()?.linkKey }

    /// Takes over a session the web layer just minted. The previous one, if any, is signed out.
    public func link(_ credentials: CarCredentials, accessToken: String, expiresInSecs: Double) async {
        let previous = try? await session()
        store.save(credentials)
        self.accessToken = accessToken
        expiresAt = clock().addingTimeInterval(expiresInSecs)
        if let previous { await Self.signOutQuietly(previous, urlSession: urlSession) }
    }

    /// The session to call the worker with, refreshed when needed; nil when nobody linked one.
    public func session() async throws -> CarSession? {
        if let task = refreshing { return try await task.value }
        guard let creds = store.load(), let base = URL(string: creds.baseURL) else { return nil }
        if let token = accessToken, clock() < expiresAt.addingTimeInterval(-60) {
            return CarSession(baseURL: base, accessToken: token, deviceId: creds.deviceId)
        }
        let task = Task { try await self.refresh(creds, base: base) }
        refreshing = task
        defer { refreshing = nil }
        return try await task.value
    }

    private func refresh(_ creds: CarCredentials, base: URL) async throws -> CarSession? {
        var req = URLRequest(url: base.appendingPathComponent("api/v1/auth/refresh"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: ["refresh_token": creds.refreshToken])
        req.timeoutInterval = 10
        let (data, response) = try await urlSession.prismData(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 || status == 403 {
            // Signed out elsewhere (or the token was replayed): forget it.
            store.save(nil)
            accessToken = nil
            return nil
        }
        guard (200 ..< 300).contains(status),
              let body = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let access = body["access_token"] as? String,
              let refresh = body["refresh_token"] as? String
        else { throw CarBrowseError.http(status: status, message: "Prism answered \(status) while refreshing the car session") }
        store.save(creds.with(refreshToken: refresh))
        accessToken = access
        expiresAt = clock().addingTimeInterval((body["expires_in_secs"] as? Double) ?? 900)
        return CarSession(baseURL: base, accessToken: access, deviceId: creds.deviceId)
    }

    /// Signs the car's session out on the worker (best effort) and forgets it.
    public func signOut() async {
        let current = try? await session()
        store.save(nil)
        accessToken = nil
        if let current { await Self.signOutQuietly(current, urlSession: urlSession) }
    }

    private static func signOutQuietly(_ session: CarSession, urlSession: URLSession) async {
        var req = URLRequest(url: session.baseURL.appendingPathComponent("api/v1/auth/logout"))
        req.httpMethod = "POST"
        req.setValue("Bearer \(session.accessToken)", forHTTPHeaderField: "Authorization")
        req.timeoutInterval = 10
        _ = try? await urlSession.prismData(for: req)
    }
}

public enum CarPlaybackError: Error, Equatable, LocalizedError {
    case needsTranscode

    public var errorDescription: String? {
        switch self {
        case .needsTranscode: return "This file needs a transcode, which car playback doesn't do yet."
        }
    }
}

/// What to hand AVPlayer for one item.
public struct CarSource: Equatable, Sendable {
    public let url: URL
    public let durationMs: Int64?
    public let mediaFileId: String
    public let delivery: String
}

/// Registers byte sources with the loopback server; a protocol so tests can stand in.
public protocol CarLoopback: Sendable {
    func registerEncrypted(presignedUrl: URL, params: PrismDecryptionParams) async throws -> URL
    func registerReader(_ reader: PlaintextRangeReader, size: UInt64, contentType: String) async throws -> URL
}

extension LoopbackDecryptServer: CarLoopback {
    public func registerEncrypted(presignedUrl: URL, params: PrismDecryptionParams) async throws -> URL {
        try await start()
        return try register(presignedUrl: presignedUrl, params: params, contentType: "application/octet-stream")
    }

    public func registerReader(_ reader: PlaintextRangeReader, size: UInt64, contentType: String) async throws -> URL {
        try await start()
        return try register(reader: reader, size: size, contentType: contentType)
    }
}

/// Opens playback sessions as the car and reports progress, like the web player does. Encrypted S3
/// goes through the loopback decryptor; worker streams go through it too, so each range request
/// carries a fresh token (an access token outlives neither an audiobook nor a long drive).
public final class CarPlaybackClient: Sendable {
    public typealias SessionProvider = @Sendable () async throws -> CarSession?

    private let session: SessionProvider
    private let loopback: CarLoopback
    private let urlSession: URLSession

    public init(session: @escaping SessionProvider, loopback: CarLoopback, urlSession: URLSession = .shared) {
        self.session = session
        self.loopback = loopback
        self.urlSession = urlSession
    }

    /// What AVPlayer plays as it is, so the worker transcodes only what it truly can't.
    public static let capabilities: [String: Any] = [
        "video_codecs": [String](),
        "audio_codecs": ["mp3", "aac", "alac", "flac", "opus", "pcm", "ac3", "eac3"],
        "containers": ["mp3", "mp4", "m4a", "m4b", "flac", "wav", "aac", "caf"],
        "supports_s3_direct_decrypt": true,
        "max_bitrate_bps": NSNull(),
    ]

    public func open(itemId: String, startPositionMs: Int64?) async throws -> CarSource {
        guard let s = try await session() else { throw CarBrowseError.notSignedIn }
        let body: [String: Any] = [
            "item_id": itemId,
            "media_file_id": NSNull(),
            "start_position_ms": startPositionMs.map { $0 as Any } ?? NSNull(),
            "audio_stream_index": NSNull(),
            "subtitle_stream_index": NSNull(),
            "capabilities": Self.capabilities,
        ]
        let res = try await call(s, method: "POST", path: "api/v1/playback/session", body: body)
        guard let delivery = res["delivery"] as? String,
              let streamURL = res["stream_url"] as? String,
              let fileId = res["media_file_id"] as? String
        else { throw CarBrowseError.http(status: 200, message: "Prism sent an incomplete playback session") }
        let duration = (res["duration_ms"] as? NSNumber)?.int64Value
        let url: URL
        switch delivery {
        case "s3_direct":
            guard let presigned = URL(string: streamURL) else { throw CarBrowseError.http(status: 200, message: "bad stream URL") }
            if let dec = res["decryption"] as? [String: Any] {
                url = try await loopback.registerEncrypted(presignedUrl: presigned, params: try PrismDecryptionParams(json: dec))
            } else {
                url = presigned
            }
        case "worker_stream":
            let abs = Self.absolute(streamURL, base: s.baseURL)
            let reader = WorkerStreamReader(url: abs, session: session, urlSession: urlSession)
            url = try await loopback.registerReader(reader, size: try await reader.size(), contentType: "application/octet-stream")
        default:
            throw CarPlaybackError.needsTranscode
        }
        return CarSource(url: url, durationMs: duration, mediaFileId: fileId, delivery: delivery)
    }

    /// `PUT /api/v1/progress/{item}`: keeps Continue Listening in step with the car.
    public func reportProgress(itemId: String, positionMs: Int64, durationMs: Int64?, playbackRate: Double, completed: Bool) async throws {
        guard let s = try await session() else { return }
        var percent = 0.0
        if let d = durationMs, d > 0 { percent = min(1, max(0, Double(positionMs) / Double(d))) }
        let body: [String: Any] = [
            "position_ms": max(0, positionMs),
            "percent_complete": completed ? 1.0 : percent,
            "playback_rate": playbackRate,
            "completed": completed,
        ]
        _ = try await call(s, method: "PUT", path: "api/v1/progress/\(itemId)", body: body)
    }

    private func call(_ s: CarSession, method: String, path: String, body: [String: Any]) async throws -> [String: Any] {
        var req = URLRequest(url: s.baseURL.appendingPathComponent(path))
        req.httpMethod = method
        req.setValue("Bearer \(s.accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        req.timeoutInterval = 15
        let (data, response) = try await urlSession.prismData(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 { throw CarBrowseError.notSignedIn }
        let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        guard (200 ..< 300).contains(status) else {
            throw CarBrowseError.http(status: status, message: (json["message"] as? String) ?? "Prism answered \(status)")
        }
        return json
    }

    static func absolute(_ path: String, base: URL) -> URL {
        if path.hasPrefix("http://") || path.hasPrefix("https://"), let u = URL(string: path) { return u }
        return URL(string: path, relativeTo: base)?.absoluteURL ?? base.appendingPathComponent(path)
    }
}

/// Ranges of a worker stream, each fetched with whatever token is current.
public struct WorkerStreamReader: PlaintextRangeReader {
    let url: URL
    let session: CarPlaybackClient.SessionProvider
    let urlSession: URLSession

    /// The stream's length, from the `Content-Range` of a one-byte request.
    public func size() async throws -> UInt64 {
        let (_, response) = try await fetch("bytes=0-0")
        let status = response.statusCode
        if status == 206, let total = response.value(forHTTPHeaderField: "Content-Range")?.split(separator: "/").last.flatMap({ UInt64($0) }) {
            return total
        }
        if status == 200, response.expectedContentLength >= 0 { return UInt64(response.expectedContentLength) }
        throw CarBrowseError.http(status: status, message: "Prism answered \(status) for the stream")
    }

    public func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8] {
        guard endExclusive > start else { return [] }
        let (data, response) = try await fetch("bytes=\(start)-\(endExclusive - 1)")
        guard response.statusCode == 206 else {
            throw CarBrowseError.http(status: response.statusCode, message: "Prism answered \(response.statusCode) for a stream range")
        }
        return [UInt8](data)
    }

    private func fetch(_ range: String) async throws -> (Data, HTTPURLResponse) {
        guard let s = try await session() else { throw CarBrowseError.notSignedIn }
        var req = URLRequest(url: url)
        req.setValue("Bearer \(s.accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue(range, forHTTPHeaderField: "Range")
        req.cachePolicy = .reloadIgnoringLocalCacheData
        req.timeoutInterval = 15
        let (data, response) = try await urlSession.prismData(for: req)
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        if http.statusCode == 401 { throw CarBrowseError.notSignedIn }
        return (data, http)
    }
}

/// When to tell the worker where the car is: every `interval` while playing, and at once on
/// pause, skip, seek or the end.
public struct CarProgressClock: Sendable {
    private let interval: TimeInterval
    private var lastReport: Date?

    public init(interval: TimeInterval = 10) {
        self.interval = interval
    }

    public mutating func shouldReport(now: Date, playing: Bool, force: Bool) -> Bool {
        if force || (playing && (lastReport.map { now.timeIntervalSince($0) >= interval } ?? true)) {
            lastReport = now
            return true
        }
        return false
    }
}
