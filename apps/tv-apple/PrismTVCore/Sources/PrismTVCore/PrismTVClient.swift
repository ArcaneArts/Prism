import Foundation
import PrismNativeCore

public enum PrismTVError: Error, LocalizedError, Sendable {
    case invalidURL(String)
    case httpError(status: Int, body: String)
    case missingStreamURL

    public var errorDescription: String? {
        switch self {
        case .invalidURL(let raw):
            return "Invalid Prism server URL: \(raw)"
        case .httpError(let status, let body):
            return body.isEmpty ? "HTTP \(status)" : "HTTP \(status): \(body)"
        case .missingStreamURL:
            return "Playback stream URL could not be resolved"
        }
    }
}

/// REST client for the Apple TV app: device-code auth, Home shelves, details, playback sessions
/// and progress heartbeats.
public final class PrismTVClient: @unchecked Sendable {
    public private(set) var baseURL: URL
    private var signIn: TVSignIn
    private let session: URLSession
    private let decoder = JSONDecoder()
    private let encoder = JSONEncoder()

    public init(baseURL: URL, accessToken: String? = nil, session: URLSession = .shared) {
        self.baseURL = Self.trimTrailingSlash(baseURL)
        self.signIn = TVSignIn(access: accessToken)
        self.session = session
    }

    /// The current token. Setting one starts a login that can't refresh, such as a seeded test token.
    public var accessToken: String? {
        get { signIn.accessToken }
        set { signIn = TVSignIn(access: newValue) }
    }

    /// Uses a saved or new login and keeps it alive. `onRefresh` must save the pair it receives:
    /// the previous refresh token no longer works. `onEnded` means the worker ended the login.
    public func use(
        _ auth: TVAuthResponse,
        onRefresh: @escaping @Sendable (TVAuthResponse) -> Void,
        onEnded: @escaping @Sendable () -> Void
    ) {
        signIn = TVSignIn(access: auth.accessToken, refreshToken: auth.refreshToken, onRefresh: onRefresh, onEnded: onEnded)
    }

    public func setBaseURL(_ url: URL) {
        self.baseURL = Self.trimTrailingSlash(url)
    }

    public func artifactURL(id: String?) -> URL? {
        guard let id, !id.isEmpty else { return nil }
        return URL(string: "\(baseURL.absoluteString)/api/v1/artifacts/\(id)")
    }

    public func serverInfo() async throws -> TVServerInfo {
        try await request(method: "GET", path: "/api/v1/info", authenticated: false)
    }

    public func startDeviceCode(deviceId: String, deviceName: String = "Apple TV") async throws -> TVDeviceCodeStart {
        let body: [String: String] = [
            "device_id": deviceId,
            "device_name": deviceName,
            "platform": "apple_tv",
        ]
        return try await request(method: "POST", path: "/api/v1/auth/device/start", jsonBody: body, authenticated: false)
    }

    public func pollDeviceCode(_ deviceCode: String) async throws -> TVDeviceCodePoll {
        let body: [String: String] = ["device_code": deviceCode]
        return try await request(method: "POST", path: "/api/v1/auth/device/token", jsonBody: body, authenticated: false)
    }

    public func watchHome() async throws -> TVWatchHome {
        try await request(method: "GET", path: "/api/v1/watch/home")
    }

    /// Movies by title, a page at a time.
    public func movies(offset: Int, limit: Int) async throws -> [TVMediaItemSummary] {
        let page: TVMoviePage = try await request(method: "GET", path: "/api/v1/watch/movies?offset=\(offset)&limit=\(limit)")
        return page.items
    }

    /// Shows, newest first, a page at a time.
    public func shows(offset: Int, limit: Int) async throws -> [TVMediaItemSummary] {
        try await request(method: "GET", path: "/api/v1/watch/items?kind=series&offset=\(offset)&limit=\(limit)")
    }

    public func collections() async throws -> [TVCollectionSummary] {
        try await request(method: "GET", path: "/api/v1/collections")
    }

    public func collectionDetail(id: String) async throws -> TVCollectionDetail {
        try await request(method: "GET", path: "/api/v1/collections/\(id)")
    }

    public func itemDetail(id: String) async throws -> TVMediaItemDetail {
        try await request(method: "GET", path: "/api/v1/items/\(id)")
    }

    public func itemChildren(id: String) async throws -> [TVMediaItemSummary] {
        try await request(method: "GET", path: "/api/v1/items/\(id)/children")
    }

    // A late progress write or stop must stay on the server and login that opened the movie.
    func playbackClient() -> PrismTVClient {
        let copy = PrismTVClient(baseURL: baseURL, session: session)
        copy.signIn = signIn
        return copy
    }

    /// Whether the worker still has a conversion, by its private playlist. Nil when it can't be reached.
    func conversionStatus(_ path: String) async -> Int? {
        guard let url = URL(string: "\(baseURL.absoluteString)\(path)") else { return nil }
        return await status(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 5))
    }

    /// Whether a playing file can still be read, by its first byte. Nil when its server can't be reached.
    func fileStatus(_ url: URL) async -> Int? {
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 5)
        request.setValue("bytes=0-0", forHTTPHeaderField: "Range")
        return await status(request)
    }

    private func status(_ request: URLRequest) async -> Int? {
        let response = try? await session.data(for: request).1
        return (response as? HTTPURLResponse)?.statusCode
    }

    func stopConversion(_ sessionId: String) async throws {
        _ = try await sendRaw(method: "DELETE", path: "/api/v1/transcode/\(sessionId)", rawBody: nil, authenticated: true)
    }

    public func createPlaybackSession(
        itemId: String,
        mediaFileId: String? = nil,
        startPositionMs: Int64? = nil
    ) async throws -> TVPlaybackSession {
        var payload: [String: Any] = [
            "item_id": itemId,
            "capabilities": [
                "video_codecs": ["h264", "hevc"],
                "audio_codecs": ["aac", "ac3", "eac3", "flac", "mp3", "alac"],
                "containers": ["mp4", "m4v", "mov"],
                "supports_s3_direct_decrypt": true,
            ],
        ]
        if let mediaFileId { payload["media_file_id"] = mediaFileId }
        if let startPositionMs, startPositionMs > 0 { payload["start_position_ms"] = startPositionMs }
        let raw = try JSONSerialization.data(withJSONObject: payload)
        return try await requestRaw(method: "POST", path: "/api/v1/playback/session", rawBody: raw, authenticated: true)
    }

    public func updateProgress(itemId: String, positionMs: Int64, durationMs: Int64, at date: Date = Date()) async throws {
        let pct = durationMs > 0 ? min(1.0, max(0.0, Double(positionMs) / Double(durationMs))) : 0.0
        let payload: [String: Any] = [
            "position_ms": max(0, positionMs),
            "percent_complete": pct,
            "playback_rate": 1.0,
            "completed": pct >= 0.92,
            "client_updated_at": PendingProgress.timestamp(date),
        ]
        let raw = try JSONSerialization.data(withJSONObject: payload)
        _ = try await sendRaw(method: "PUT", path: "/api/v1/progress/\(itemId)", rawBody: raw, authenticated: true)
    }

    public func logout() async throws {
        _ = try await sendRaw(method: "POST", path: "/api/v1/auth/logout", rawBody: nil, authenticated: true)
    }

    // MARK: - Internal HTTP

    private static func trimTrailingSlash(_ url: URL) -> URL {
        var s = url.absoluteString
        while s.hasSuffix("/") { s.removeLast() }
        return URL(string: s) ?? url
    }

    private func request<T: Decodable>(
        method: String,
        path: String,
        authenticated: Bool = true
    ) async throws -> T {
        let data = try await sendRaw(method: method, path: path, rawBody: nil, authenticated: authenticated)
        return try decoder.decode(T.self, from: data)
    }

    private func request<B: Encodable, T: Decodable>(
        method: String,
        path: String,
        jsonBody: B,
        authenticated: Bool = true
    ) async throws -> T {
        let body = try encoder.encode(jsonBody)
        return try await requestRaw(method: method, path: path, rawBody: body, authenticated: authenticated)
    }

    private func requestRaw<T: Decodable>(
        method: String,
        path: String,
        rawBody: Data?,
        authenticated: Bool
    ) async throws -> T {
        let data = try await sendRaw(method: method, path: path, rawBody: rawBody, authenticated: authenticated)
        return try decoder.decode(T.self, from: data)
    }

    private func sendRaw(
        method: String,
        path: String,
        rawBody: Data?,
        authenticated: Bool
    ) async throws -> Data {
        let signIn = signIn
        guard authenticated, let token = signIn.accessToken else {
            return try await send(method: method, path: path, rawBody: rawBody, token: nil)
        }
        do {
            return try await send(method: method, path: path, rawBody: rawBody, token: token)
        } catch let refused as PrismTVError {
            guard case .httpError(status: 401, _) = refused,
                  let fresh = try await signIn.renewed(after: token, using: { try await self.refresh($0) })
            else { throw refused }
            return try await send(method: method, path: path, rawBody: rawBody, token: fresh)
        }
    }

    private func refresh(_ refreshToken: String) async throws -> TVAuthResponse {
        let body = try encoder.encode(["refresh_token": refreshToken])
        let data = try await send(method: "POST", path: "/api/v1/auth/refresh", rawBody: body, token: nil)
        return try decoder.decode(TVAuthResponse.self, from: data)
    }

    private func send(method: String, path: String, rawBody: Data?, token: String?) async throws -> Data {
        guard let url = URL(string: "\(baseURL.absoluteString)\(path)") else {
            throw PrismTVError.invalidURL("\(baseURL.absoluteString)\(path)")
        }
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let rawBody {
            req.httpBody = rawBody
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        let (data, resp) = try await session.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let text = String(data: data, encoding: .utf8) ?? ""
            throw PrismTVError.httpError(status: status, body: text)
        }
        return data
    }
}
