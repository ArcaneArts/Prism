import Foundation

/// CarPlay playback with the app closed: the car's own worker session, playback sessions turned
/// into URLs AVPlayer can open, and progress reports. The CarPlay templates live in the plugin.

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
            return CarSession(baseURL: base, accessToken: token, deviceId: creds.deviceId, linkKey: creds.linkKey)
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
        return CarSession(baseURL: base, accessToken: access, deviceId: creds.deviceId, linkKey: creds.linkKey)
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
    case missingNativeLink
    case cannotPlay

    public var errorDescription: String? {
        switch self {
        case .missingNativeLink: return "The worker didn't return a usable car playback link. Update the worker and try again."
        case .cannotPlay: return "CarPlay couldn't play this audio. Try opening it again."
        }
    }
}

private struct CarConversion: Equatable, Sendable {
    let worker: URL
    let id: UUID

    func playlist(_ path: String?) -> URL? {
        let prefix = "/api/v1/transcode/\(id.uuidString.lowercased())/native/"
        let suffix = "/index.m3u8"
        guard let path, path.hasPrefix(prefix), path.hasSuffix(suffix) else { return nil }
        let token = path.dropFirst(prefix.count).dropLast(suffix.count)
        guard !token.isEmpty, token.allSatisfy({
            $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_")
        }) else { return nil }
        return worker.appendingPathComponent(path)
    }
}

public struct CarSource: Equatable, Sendable {
    public let url: URL
    public let durationMs: Int64?
    public let mediaFileId: String
    public let delivery: String
    public let streamStartMs: Int64
    let ownerKey: String?
    fileprivate let conversion: CarConversion?

    public var isConverted: Bool { conversion != nil }
}

/// Registers byte sources with the loopback server; a protocol so tests can stand in.
public protocol CarLoopback: Sendable {
    func registerEncrypted(link: S3PlaybackLink, params: PrismDecryptionParams, contentType: String) async throws -> URL
    func registerReader(_ reader: PlaintextRangeReader, size: UInt64, contentType: String) async throws -> URL
    func unregister(_ url: URL)
}

extension LoopbackDecryptServer: CarLoopback {
    public func registerEncrypted(link: S3PlaybackLink, params: PrismDecryptionParams, contentType: String) async throws -> URL {
        try await start()
        return try register(link: link, params: params, contentType: contentType)
    }

    public func registerReader(_ reader: PlaintextRangeReader, size: UInt64, contentType: String) async throws -> URL {
        try await start()
        return try register(reader: reader, size: size, contentType: contentType, windowBytes: 65_536)
    }
}

/// Opens playback sessions as the car and reports progress, like the web player does. Encrypted S3
/// goes through the loopback decryptor; worker streams go through it too, so each range request
/// carries a fresh token (an access token outlives neither an audiobook nor a long drive).
public final class CarPlaybackClient: Sendable {
    public typealias SessionProvider = @Sendable () async throws -> CarSession?
    /// Who's linked (`baseUrl|userId|profile`), known even with no signal; nil when nobody is.
    public typealias OwnerProvider = @Sendable () async -> String?

    private let session: SessionProvider
    private let loopback: CarLoopback
    private let urlSession: URLSession
    private let owner: OwnerProvider?
    private let progressQueue: ProgressQueue?

    /// With `owner` and `progressQueue`, progress that can't reach the worker is kept and sent on
    /// the next report or `replayProgress()`.
    public init(
        session: @escaping SessionProvider,
        loopback: CarLoopback,
        urlSession: URLSession = .shared,
        owner: OwnerProvider? = nil,
        progressQueue: ProgressQueue? = nil
    ) {
        self.session = session
        self.loopback = loopback
        self.urlSession = urlSession
        self.owner = owner
        self.progressQueue = progressQueue
    }

    /// What AVPlayer plays as it is, so the worker transcodes only what it truly can't.
    public static let capabilities: [String: Any] = [
        "video_codecs": [String](),
        "audio_codecs": ["mp3", "aac", "alac", "flac", "opus", "pcm", "ac3", "eac3"],
        "containers": ["mp3", "mp4", "m4a", "m4b", "flac", "wav", "aac", "caf"],
        "supports_s3_direct_decrypt": true,
        "max_bitrate_bps": NSNull(),
    ]

    public func open(itemId: String, startPositionMs: Int64?, mediaFileId: String? = nil) async throws -> CarSource {
        let ownerKey = await owner?()
        guard let s = try await session(), await owner?() == ownerKey else { throw CarBrowseError.notSignedIn }
        let body: [String: Any] = [
            "item_id": itemId,
            "media_file_id": mediaFileId.map { $0 as Any } ?? NSNull(),
            "start_position_ms": startPositionMs.map { $0 as Any } ?? NSNull(),
            "audio_stream_index": NSNull(),
            "subtitle_stream_index": NSNull(),
            "capabilities": Self.capabilities,
        ]
        let res = try await call(s, method: "POST", path: "api/v1/playback/session", body: body)
        let duration = (res["duration_ms"] as? NSNumber)?.int64Value
        if res["delivery"] as? String == "worker_hls" {
            guard let rawId = res["session_id"] as? String, let id = UUID(uuidString: rawId) else {
                throw CarPlaybackError.missingNativeLink
            }
            let conversion = CarConversion(worker: s.baseURL, id: id)
            guard let url = conversion.playlist(res["native_hls_url"] as? String),
                  let fileId = res["media_file_id"] as? String,
                  let offset = res["stream_start_ms"] as? Int64, offset >= 0 else {
                await release(conversion)
                throw CarPlaybackError.missingNativeLink
            }
            return CarSource(url: url, durationMs: duration, mediaFileId: fileId, delivery: "worker_hls",
                             streamStartMs: offset, ownerKey: ownerKey, conversion: conversion)
        }
        guard let delivery = res["delivery"] as? String,
              let streamURL = res["stream_url"] as? String,
              let fileId = res["media_file_id"] as? String
        else { throw CarBrowseError.http(status: 200, message: "Prism sent an incomplete playback session") }
        let url: URL
        switch delivery {
        case "s3_direct":
            let presigned = try Self.storageURL(res)
            let params = try Self.decryption(res)
            let id = (res["session_id"] as? String).flatMap(UUID.init(uuidString:))
            let link = storageLink(url: presigned, id: id, response: res, params: params, openedBy: s, ownerKey: ownerKey)
            let contentType = res["content_type"] as? String ?? "application/octet-stream"
            if let params {
                url = try await loopback.registerEncrypted(link: link, params: params, contentType: contentType)
            } else if id != nil {
                let reader = try await RawS3RangeReader(link: link) { [owner] in await owner?() == ownerKey }
                url = try await loopback.registerReader(reader, size: reader.size, contentType: contentType)
            } else {
                url = presigned
            }
        case "worker_stream":
            guard streamURL == "/api/v1/stream/\(fileId)" else { throw CarPlaybackError.cannotPlay }
            let base = s.baseURL
            let reader = WorkerStreamReader(url: base.appendingPathComponent(streamURL), session: { [session, owner] in
                guard let current = try await session(), current.baseURL == base, await owner?() == ownerKey else { return nil }
                return current
            }, urlSession: urlSession)
            let info = try await reader.streamInfo()
            url = try await loopback.registerReader(reader, size: info.size, contentType: info.contentType)
        default:
            throw CarPlaybackError.cannotPlay
        }
        return CarSource(url: url, durationMs: duration, mediaFileId: fileId, delivery: delivery,
                         streamStartMs: 0, ownerKey: ownerKey, conversion: nil)
    }

    private static func storageURL(_ response: [String: Any]) throws -> URL {
        guard let path = response["stream_url"] as? String, let url = URL(string: path),
              url.scheme == "https" || url.scheme == "http", url.host?.isEmpty == false,
              url.user == nil, url.password == nil else { throw CarPlaybackError.cannotPlay }
        return url
    }

    private static func decryption(_ response: [String: Any]) throws -> PrismDecryptionParams? {
        guard let raw = response["decryption"], !(raw is NSNull) else { return nil }
        guard let value = raw as? [String: Any] else { throw CarPlaybackError.cannotPlay }
        return try PrismDecryptionParams(json: value)
    }

    private func storageLink(url: URL, id: UUID?, response: [String: Any], params: PrismDecryptionParams?,
                             openedBy: CarSession, ownerKey: String?) -> S3PlaybackLink {
        guard let id else { return S3PlaybackLink(url: url) }
        return S3PlaybackLink(url: url, expiresAt: Self.expiry(response)) { [weak self] in
            guard let self, let current = try await self.session(), current.baseURL == openedBy.baseURL,
                  current.deviceId == openedBy.deviceId, current.linkKey == openedBy.linkKey,
                  current.linkKey != nil || current.accessToken == openedBy.accessToken,
                  await self.owner?() == ownerKey else { throw CarBrowseError.notSignedIn }
            let renewed = try await self.call(current, method: "POST", path: "api/v1/playback/session/\(id.uuidString.lowercased())/renew")
            guard await self.owner?() == ownerKey, let raw = renewed["session_id"] as? String,
                  UUID(uuidString: raw) == id, try Self.decryption(renewed) == params else { throw CarPlaybackError.cannotPlay }
            return (try Self.storageURL(renewed), Self.expiry(renewed))
        }
    }

    private static func expiry(_ response: [String: Any]) -> Date? {
        guard let value = response["expires_at"] as? String else { return nil }
        let formatter = ISO8601DateFormatter()
        if value.contains(".") { formatter.formatOptions.insert(.withFractionalSeconds) }
        return formatter.date(from: value)
    }

    public func close(_ source: CarSource) async {
        if let conversion = source.conversion {
            await release(conversion)
        } else {
            loopback.unregister(source.url)
        }
    }

    private func release(_ conversion: CarConversion) async {
        guard let current = try? await session(), current.baseURL == conversion.worker else { return }
        _ = try? await call(current, method: "DELETE", path: "api/v1/transcode/\(conversion.id.uuidString.lowercased())")
    }

    /// `PUT /api/v1/progress/{item}`: keeps Continue Listening in step with the car. Each write
    /// carries the time it was made here; one that can't get through (no signal on the road) is
    /// queued and goes out, oldest first, ahead of the next one that can.
    public func reportProgress(
        itemId: String,
        positionMs: Int64,
        durationMs: Int64?,
        playbackRate: Double,
        completed: Bool,
        sourceOwner: String? = nil,
        at recordedAt: Date = Date()
    ) async throws {
        var percent = 0.0
        if let d = durationMs, d > 0 { percent = min(1, max(0, Double(positionMs) / Double(d))) }
        let currentOwner = await owner?()
        let entry = PendingProgress(
            owner: sourceOwner ?? currentOwner ?? "",
            itemId: itemId,
            positionMs: positionMs,
            percentComplete: completed ? 1.0 : percent,
            playbackRate: playbackRate,
            completed: completed,
            recordedAt: recordedAt
        )
        do {
            _ = await replayProgress()
            try await send(entry)
            await progressQueue?.remove(supersededBy: entry)
        } catch {
            guard let queue = progressQueue, !entry.owner.isEmpty, ProgressQueue.isRetryable(error) else { throw error }
            await queue.enqueue(entry)
        }
    }

    /// Sends progress queued while the worker was out of reach. Returns nil with nothing to send.
    @discardableResult
    public func replayProgress() async -> ProgressFlush? {
        guard let queue = progressQueue, let who = await owner?(), await !queue.pending(owner: who).isEmpty else { return nil }
        return await queue.flush(owner: who) { [self] entry in try await self.send(entry) }
    }

    private func send(_ entry: PendingProgress) async throws {
        guard let s = try await session(), (await owner?() ?? "") == entry.owner else { throw CarBrowseError.notSignedIn }
        _ = try await call(s, method: "PUT", path: "api/v1/progress/\(entry.itemId)", body: entry.body)
    }

    private func call(_ s: CarSession, method: String, path: String, body: [String: Any]? = nil) async throws -> [String: Any] {
        var req = URLRequest(url: s.baseURL.appendingPathComponent(path))
        req.httpMethod = method
        req.setValue("Bearer \(s.accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body { req.httpBody = try JSONSerialization.data(withJSONObject: body) }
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
}

/// Ranges of a worker stream, each fetched with whatever token is current.
public struct WorkerStreamReader: PlaintextRangeReader {
    let url: URL
    let session: CarPlaybackClient.SessionProvider
    let urlSession: URLSession

    func streamInfo() async throws -> (size: UInt64, contentType: String) {
        let (_, response) = try await fetch("bytes=0-0")
        let status = response.statusCode
        let contentType = response.mimeType ?? "application/octet-stream"
        if status == 206, let total = response.value(forHTTPHeaderField: "Content-Range")?.split(separator: "/").last.flatMap({ UInt64($0) }) {
            return (total, contentType)
        }
        if status == 200, response.expectedContentLength >= 0 { return (UInt64(response.expectedContentLength), contentType) }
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
