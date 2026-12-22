import Foundation

/// The worker's car tree (`GET /api/v1/car/browse?node=`) for CarPlay. Foundation only, so
/// `swift test` covers it on macOS; the CarPlay templates live in the plugin target.

/// Who the head unit browses as: the signed-in app's worker, token and offline device id.
public struct CarSession: Equatable, Sendable {
    public let baseURL: URL
    public let accessToken: String
    public let deviceId: String?
    public let linkKey: String?

    public init(baseURL: URL, accessToken: String, deviceId: String?, linkKey: String? = nil) {
        self.baseURL = baseURL
        self.accessToken = accessToken
        self.deviceId = deviceId
        self.linkKey = linkKey
    }
}

public struct CarNode: Equatable, Sendable, Decodable {
    /// Pass back as `node` for a folder; the item id for something playable.
    public let id: String
    public let title: String
    public let subtitle: String?
    /// As the worker sends it (a path); see `CarBrowseClient.artworkURL`.
    public let artworkPath: String?
    public let browsable: Bool
    public let playable: Bool
    public let itemId: String?
    public let itemKind: String?
    public let durationMs: Int64?
    public let progressMs: Int64?

    public var spokenWord: Bool { itemKind == "audiobook" || itemKind == "podcast_episode" }
    public var queuedStartMs: Int64? { spokenWord ? progressMs : nil }

    enum CodingKeys: String, CodingKey {
        case id, title, subtitle, browsable, playable
        case artworkPath = "artwork_url"
        case itemId = "item_id"
        case itemKind = "item_kind"
        case durationMs = "duration_ms"
        case progressMs = "progress_ms"
    }

    public init(id: String, title: String, subtitle: String? = nil, artworkPath: String? = nil, browsable: Bool, playable: Bool,
                itemId: String? = nil, itemKind: String? = nil, durationMs: Int64? = nil, progressMs: Int64? = nil) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.artworkPath = artworkPath
        self.browsable = browsable
        self.playable = playable
        self.itemId = itemId
        self.itemKind = itemKind
        self.durationMs = durationMs
        self.progressMs = progressMs
    }
}

public struct CarPage: Equatable, Sendable, Decodable {
    public let node: String
    public let title: String
    public let children: [CarNode]
}

public enum CarBrowseError: Error, Equatable, LocalizedError {
    case notSignedIn
    case http(status: Int, message: String)

    public var errorDescription: String? {
        switch self {
        case .notSignedIn: return "Open Prism on your iPhone and sign in."
        case let .http(_, message): return message
        }
    }
}

public final class CarBrowseClient: @unchecked Sendable {
    public static let root = "root"
    public static let downloads = "downloads"

    private let session: @Sendable () async throws -> CarSession?
    private let urlSession: URLSession

    /// `session` may refresh a token first (the car's own session), so it's async.
    public init(session: @escaping @Sendable () async throws -> CarSession?, urlSession: URLSession = .shared) {
        self.session = session
        self.urlSession = urlSession
    }

    public func browse(_ node: String) async throws -> CarPage {
        guard let s = try await session() else { throw CarBrowseError.notSignedIn }
        var comps = URLComponents(url: s.baseURL.appendingPathComponent("api/v1/car/browse"), resolvingAgainstBaseURL: false)!
        var items = [URLQueryItem(name: "node", value: node)]
        if node == Self.downloads, let device = s.deviceId, !device.isEmpty {
            items.append(URLQueryItem(name: "device_id", value: device))
        }
        comps.queryItems = items
        // URLComponents leaves ":" and "+" alone; encode them so show names survive.
        comps.percentEncodedQuery = comps.percentEncodedQuery?
            .replacingOccurrences(of: "+", with: "%2B")
            .replacingOccurrences(of: ":", with: "%3A")
        var req = URLRequest(url: comps.url!)
        req.setValue("Bearer \(s.accessToken)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.timeoutInterval = 10
        let (data, response) = try await urlSession.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 { throw CarBrowseError.notSignedIn }
        guard (200 ..< 300).contains(status) else {
            let message = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["message"] as? String
            throw CarBrowseError.http(status: status, message: message ?? "Prism answered \(status)")
        }
        return try JSONDecoder().decode(CarPage.self, from: data)
    }

    /// Head units fetch artwork without our headers, so the token rides in the query.
    public static func artworkURL(_ path: String?, session: CarSession) -> URL? {
        guard let path, !path.isEmpty else { return nil }
        let abs = path.hasPrefix("http") ? URL(string: path) : URL(string: path, relativeTo: session.baseURL)?.absoluteURL
        guard let abs, var comps = URLComponents(url: abs, resolvingAgainstBaseURL: true) else { return nil }
        comps.queryItems = (comps.queryItems ?? []) + [URLQueryItem(name: "token", value: session.accessToken)]
        return comps.url
    }
}

/// Pages CarPlay has opened, for queue building: pick track 3 of an album and the album plays
/// from track 3.
public actor CarLibrary {
    private let client: CarBrowseClient
    private var pages: [String: CarPage] = [:]
    private var parentOf: [String: String] = [:]
    private var nodes: [String: CarNode] = [:]

    public init(client: CarBrowseClient) {
        self.client = client
    }

    public func children(of parent: String) async throws -> [CarNode] {
        let page = try await client.browse(parent)
        pages[parent] = page
        for c in page.children {
            nodes[c.id] = c
            parentOf[c.id] = parent
        }
        return page.children
    }

    public func node(_ id: String) -> CarNode? { nodes[id] }

    public func queue(for itemId: String) -> (items: [CarNode], start: Int) {
        if let parent = parentOf[itemId], let page = pages[parent] {
            let siblings = page.children.filter(\.playable)
            if let i = siblings.firstIndex(where: { $0.id == itemId }) { return (siblings, i) }
        }
        if let n = nodes[itemId], n.playable { return ([n], 0) }
        return ([], 0)
    }

    public func clear() {
        pages = [:]
        parentOf = [:]
        nodes = [:]
    }
}

/// The `remoteCommand` event the web layer receives when CarPlay picks a queue.
public enum CarPlayItems {
    public static func payload(_ items: [CarNode], start: Int, startPositionMs: Int64? = nil) -> [String: Any] {
        let clamped = items.isEmpty ? 0 : min(max(0, start), items.count - 1)
        let list: [[String: Any]] = items.enumerated().map { i, n in
            var o: [String: Any] = [
                "id": n.itemId ?? n.id,
                "title": n.title,
                "itemKind": n.itemKind ?? "track",
            ]
            if let s = n.subtitle { o["subtitle"] = s }
            if let d = n.durationMs { o["durationMs"] = d }
            let resume = i == clamped ? (startPositionMs ?? n.progressMs) : n.queuedStartMs
            if let r = resume, r > 0 { o["startPositionMs"] = r }
            return o
        }
        return ["action": "playItems", "items": list, "startIndex": clamped]
    }
}
