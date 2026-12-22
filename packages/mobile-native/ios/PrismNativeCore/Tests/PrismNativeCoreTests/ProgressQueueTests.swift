import Foundation
@testable import PrismNativeCore
import XCTest

/// Car progress made with no signal is kept with the phone's time and replayed when the worker is
/// back, oldest first, only for the profile that made it.
final class ProgressQueueTests: XCTestCase {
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
        }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubWorkerProtocol.self]
        urlSession = URLSession(configuration: config)
    }

    private func setOffline(_ offline: Bool) {
        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.offline = offline }
    }

    private func puts() -> [StubWorkerProtocol.Seen] {
        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.seen.filter { $0.method == "PUT" } }
    }

    /// A linked car whose owner can be switched (as relinking to another profile does).
    private func car(store: PendingProgressStore, owner: OwnerBox) async -> CarPlaybackClient {
        let auth = CarAuth(store: MemoryCarStore(), urlSession: urlSession, clock: TestClock().read)
        await auth.link(
            CarCredentials(baseURL: base, refreshToken: "r0", deviceId: "phone-1", linkKey: "home|ana|main"),
            accessToken: "a0",
            expiresInSecs: 900
        )
        return CarPlaybackClient(
            session: { try await auth.session() },
            loopback: RecordingLoopback(),
            urlSession: urlSession,
            owner: { owner.value },
            progressQueue: ProgressQueue(store: store)
        )
    }

    func testOfflineReportsAreKeptWithTheirTimeAndReplayedOldestFirst() async throws {
        let store = MemoryPendingProgressStore()
        let owner = OwnerBox("home|ana|main")
        let client = await car(store: store, owner: owner)
        let t0 = Date(timeIntervalSince1970: 1_800_000_000)

        setOffline(true)
        try await client.reportProgress(itemId: "book", positionMs: 10_000, durationMs: 100_000, playbackRate: 1, completed: false, at: t0)
        try await client.reportProgress(itemId: "song", positionMs: 2_000, durationMs: 4_000, playbackRate: 1, completed: false, at: t0 + 5)
        try await client.reportProgress(itemId: "book", positionMs: 30_000, durationMs: 100_000, playbackRate: 1, completed: false, at: t0 + 10)
        XCTAssertEqual(puts().count, 0)
        let queued = await ProgressQueue(store: store).pending()
        XCTAssertEqual(queued.map(\.itemId), ["song", "book"], "only the newest write per item, oldest first")
        XCTAssertEqual(queued.last?.positionMs, 30_000)

        // Back in coverage: the next report sends the backlog first, each with its own time.
        setOffline(false)
        try await client.reportProgress(itemId: "podcast", positionMs: 500, durationMs: 1_000, playbackRate: 1, completed: false, at: t0 + 60)
        let sent = puts()
        XCTAssertEqual(sent.map(\.path), ["/api/v1/progress/song", "/api/v1/progress/book", "/api/v1/progress/podcast"])
        XCTAssertEqual(sent.map { $0.body["client_updated_at"] as? String }, [
            "2027-01-15T08:00:05.000Z", "2027-01-15T08:00:10.000Z", "2027-01-15T08:01:00.000Z",
        ])
        XCTAssertEqual(sent[1].body["position_ms"] as? Int, 30_000)
        XCTAssertEqual(sent[1].body["percent_complete"] as? Double ?? 0, 0.3, accuracy: 1e-9)
        let left = await ProgressQueue(store: store).pending()
        XCTAssertTrue(left.isEmpty)
    }

    func testLateReportFromRetiredSourceNeverUsesNewProfile() async throws {
        let owner = OwnerBox("home|ana|main")
        let store = MemoryPendingProgressStore()
        let client = await car(store: store, owner: owner)
        let source = try await client.open(itemId: "converted", startPositionMs: nil)
        owner.value = "home|ana|kids"
        try await client.reportProgress(itemId: "converted", positionMs: 8_500, durationMs: 24_000,
                                        playbackRate: 1, completed: false, sourceOwner: source.ownerKey)
        XCTAssertTrue(puts().isEmpty)
        owner.value = "home|ana|main"
        let flushed = await client.replayProgress()
        XCTAssertEqual(flushed?.sent, 1)
        XCTAssertEqual(puts().map(\.path), ["/api/v1/progress/converted"])
        await client.close(source)
    }

    func testRelinkDuringRefreshKeepsReportForItsOriginalProfile() async throws {
        let owner = OwnerBox("home|ana|main")
        let queue = ProgressQueue(store: MemoryPendingProgressStore())
        let session = CarSession(baseURL: URL(string: base)!, accessToken: "a0", deviceId: "phone-1")
        let client = CarPlaybackClient(session: {
            owner.value = "home|ana|kids"
            return session
        }, loopback: RecordingLoopback(), urlSession: urlSession, owner: { owner.value }, progressQueue: queue)
        try await client.reportProgress(itemId: "book", positionMs: 700, durationMs: 2_000, playbackRate: 1, completed: false)
        let pending = await queue.pending()
        XCTAssertEqual(pending.map(\.owner), ["home|ana|main"])
        XCTAssertTrue(puts().isEmpty)
    }

    func testReplaySendsOnlyTheLinkedProfilesWrites() async throws {
        let store = MemoryPendingProgressStore()
        let owner = OwnerBox("home|ana|main")
        let client = await car(store: store, owner: owner)
        setOffline(true)
        try await client.reportProgress(itemId: "main-book", positionMs: 1, durationMs: 10, playbackRate: 1, completed: false)
        owner.value = "home|ana|kids"
        try await client.reportProgress(itemId: "kids-book", positionMs: 1, durationMs: 10, playbackRate: 1, completed: false)

        setOffline(false)
        let flushed = await client.replayProgress()
        XCTAssertEqual(flushed?.sent, 1)
        XCTAssertEqual(puts().map(\.path), ["/api/v1/progress/kids-book"])
        let left = await ProgressQueue(store: store).pending()
        XCTAssertEqual(left.map(\.owner), ["home|ana|main"], "kept until that profile is linked again")
        let nothing = await client.replayProgress()
        XCTAssertNil(nothing)
    }

    func testRefusedWritesAreDroppedAndBusyOnesKept() async throws {
        let store = MemoryPendingProgressStore()
        let client = await car(store: store, owner: OwnerBox("home|ana|main"))
        setOffline(true)
        try await client.reportProgress(itemId: "gone", positionMs: 1, durationMs: 10, playbackRate: 1, completed: false)
        setOffline(false)

        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.progressStatus = 503 }
        let busy = await client.replayProgress()
        XCTAssertEqual(busy, ProgressFlush(sent: 0, dropped: 0, kept: 1))

        StubWorkerProtocol.lock.withLock { StubWorkerProtocol.progressStatus = 404 }
        let refused = await client.replayProgress()
        XCTAssertEqual(refused, ProgressFlush(sent: 0, dropped: 1, kept: 0))
        do {
            try await client.reportProgress(itemId: "gone", positionMs: 2, durationMs: 10, playbackRate: 1, completed: false)
            XCTFail("a refusal isn't queued")
        } catch let e as CarBrowseError {
            XCTAssertEqual(e, .http(status: 404, message: "Prism answered 404"))
        }
        let left = await ProgressQueue(store: store).pending()
        XCTAssertTrue(left.isEmpty)
    }

    func testTheQueueSurvivesARestartOnDisk() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("prism-progress-\(UUID().uuidString)/pending.json")
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        let entry = PendingProgress(owner: "o", itemId: "i", positionMs: 5, percentComplete: 0.5, playbackRate: 1.5, completed: false, recordedAt: Date(timeIntervalSince1970: 1_800_000_000.25))
        await ProgressQueue(store: FilePendingProgressStore(url: url)).enqueue(entry)
        let reopened = await ProgressQueue(store: FilePendingProgressStore(url: url)).pending()
        XCTAssertEqual(reopened, [entry])
        await ProgressQueue(store: FilePendingProgressStore(url: url)).remove(supersededBy: entry)
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path), "an empty queue leaves no file")
    }

    func testRetryableErrors() {
        XCTAssertTrue(ProgressQueue.isRetryable(URLError(.notConnectedToInternet)))
        XCTAssertTrue(ProgressQueue.isRetryable(CarBrowseError.notSignedIn))
        for s in [408, 429, 500, 503] { XCTAssertTrue(ProgressQueue.isRetryable(CarBrowseError.http(status: s, message: ""))) }
        for s in [400, 403, 404] { XCTAssertFalse(ProgressQueue.isRetryable(CarBrowseError.http(status: s, message: ""))) }
    }
}

final class OwnerBox: @unchecked Sendable {
    private let lock = NSLock()
    private var current: String?
    init(_ value: String?) { current = value }
    var value: String? {
        get { lock.withLock { current } }
        set { lock.withLock { current = newValue } }
    }
}
