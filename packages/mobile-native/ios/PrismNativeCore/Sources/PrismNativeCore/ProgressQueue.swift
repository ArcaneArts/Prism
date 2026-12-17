import Foundation

/// A progress write the car couldn't deliver (no signal, the worker down, the session refreshing),
/// kept with the time it was made on the phone and sent again later. The worker keeps a write only
/// when it's newer than what it holds, so a late replay never rewinds a position another device
/// moved on. `owner` is the car link's `baseUrl|userId|profile`: a flush sends only the current
/// owner's writes, so relinking to another profile never files one profile's progress under another.
public struct PendingProgress: Codable, Equatable, Sendable {
    public let owner: String
    public let itemId: String
    public let positionMs: Int64
    public let percentComplete: Double
    public let playbackRate: Double
    public let completed: Bool
    public let recordedAt: Date

    public init(owner: String, itemId: String, positionMs: Int64, percentComplete: Double, playbackRate: Double, completed: Bool, recordedAt: Date) {
        self.owner = owner
        self.itemId = itemId
        self.positionMs = positionMs
        self.percentComplete = percentComplete
        self.playbackRate = playbackRate
        self.completed = completed
        self.recordedAt = recordedAt
    }

    /// The body of `PUT /api/v1/progress/{item}`.
    public var body: [String: Any] {
        [
            "position_ms": max(0, positionMs),
            "percent_complete": percentComplete,
            "playback_rate": playbackRate,
            "completed": completed,
            "client_updated_at": Self.timestamp(recordedAt),
        ]
    }

    public static func timestamp(_ date: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: date)
    }
}

/// Where queued writes live: a file in the app, memory in tests.
public protocol PendingProgressStore: Sendable {
    func load() -> [PendingProgress]
    func save(_ entries: [PendingProgress])
}

public final class FilePendingProgressStore: PendingProgressStore, @unchecked Sendable {
    private let url: URL
    private let lock = NSLock()

    public init(url: URL) {
        self.url = url
    }

    /// `Application Support/Prism/pending-progress.json`.
    public static func standard() -> FilePendingProgressStore {
        let dir = (FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory).appendingPathComponent("Prism", isDirectory: true)
        return FilePendingProgressStore(url: dir.appendingPathComponent("pending-progress.json"))
    }

    public func load() -> [PendingProgress] {
        lock.lock()
        defer { lock.unlock() }
        guard let data = try? Data(contentsOf: url) else { return [] }
        return (try? JSONDecoder().decode([PendingProgress].self, from: data)) ?? []
    }

    public func save(_ entries: [PendingProgress]) {
        lock.lock()
        defer { lock.unlock() }
        if entries.isEmpty {
            try? FileManager.default.removeItem(at: url)
            return
        }
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        if let data = try? JSONEncoder().encode(entries) { try? data.write(to: url, options: .atomic) }
    }
}

public final class MemoryPendingProgressStore: PendingProgressStore, @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [PendingProgress]

    public init(_ entries: [PendingProgress] = []) {
        self.entries = entries
    }

    public func load() -> [PendingProgress] {
        lock.lock()
        defer { lock.unlock() }
        return entries
    }

    public func save(_ entries: [PendingProgress]) {
        lock.lock()
        defer { lock.unlock() }
        self.entries = entries
    }
}

public struct ProgressFlush: Equatable, Sendable {
    public var sent = 0
    public var dropped = 0
    /// Still queued: the worker was unreachable part way.
    public var kept = 0
}

/// Keeps only the newest write per item (an older one would be ignored by the worker anyway).
public actor ProgressQueue {
    private let store: PendingProgressStore
    private var flushing: Task<ProgressFlush, Never>?

    public init(store: PendingProgressStore) {
        self.store = store
    }

    /// Queued writes, oldest first.
    public func pending(owner: String? = nil) -> [PendingProgress] {
        store.load().filter { owner == nil || $0.owner == owner }.sorted { $0.recordedAt < $1.recordedAt }
    }

    public func enqueue(_ entry: PendingProgress) {
        var all = store.load()
        if let existing = all.first(where: { $0.owner == entry.owner && $0.itemId == entry.itemId }) {
            if existing.recordedAt > entry.recordedAt { return }
            all.removeAll { $0 == existing }
        }
        all.append(entry)
        store.save(all)
    }

    /// Forgets queued writes for the item that `entry` (just delivered) supersedes.
    public func remove(supersededBy entry: PendingProgress) {
        store.save(store.load().filter { !($0.owner == entry.owner && $0.itemId == entry.itemId && $0.recordedAt <= entry.recordedAt) })
    }

    /// Sends `owner`'s writes oldest first, stopping while the worker is unreachable. One flush at
    /// a time: a reconnect and a progress report often arrive together.
    public func flush(owner: String, send: @escaping @Sendable (PendingProgress) async throws -> Void) async -> ProgressFlush {
        if let running = flushing { return await running.value }
        let mine = pending(owner: owner)
        let task = Task { await self.run(mine, send: send) }
        flushing = task
        defer { flushing = nil }
        return await task.value
    }

    private func run(_ entries: [PendingProgress], send: @Sendable (PendingProgress) async throws -> Void) async -> ProgressFlush {
        var result = ProgressFlush()
        for (i, entry) in entries.enumerated() {
            do {
                try await send(entry)
                result.sent += 1
            } catch {
                if Self.isRetryable(error) {
                    result.kept = entries.count - i
                    break
                }
                result.dropped += 1
            }
            remove(supersededBy: entry)
        }
        return result
    }

    /// Worth trying again: no answer (offline, timed out), signed out for now (the session is
    /// refreshing), or the worker busy or broken. A refusal (the item is gone or no longer allowed)
    /// won't get better.
    public static func isRetryable(_ error: Error) -> Bool {
        switch error {
        case is URLError: return true
        case CarBrowseError.notSignedIn: return true
        case let CarBrowseError.http(status, _): return status == 0 || status == 408 || status == 429 || status >= 500
        default: return false
        }
    }
}
