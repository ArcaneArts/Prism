import AVFoundation
import PrismNativeCore
@testable import PrismTVCore
import XCTest

final class TVSignInTests: XCTestCase {
    private final class Log: @unchecked Sendable {
        private let lock = NSLock()
        private var entries: [String] = []
        func add(_ entry: String) { lock.withLock { entries.append(entry) } }
        var all: [String] { lock.withLock { entries } }
    }

    private static func pair(_ number: Int) -> TVAuthResponse {
        TVAuthResponse(
            accessToken: "access\(number)", refreshToken: "refresh\(number)", expiresInSecs: 900,
            user: TVUser(id: "u", username: "viewer", displayName: "Viewer", isAdmin: false, isOwner: false)
        )
    }

    func testRequestsRefusedTogetherShareOneRefreshSavedBeforeUse() async throws {
        let log = Log()
        let signIn = TVSignIn(access: "access1", refreshToken: "refresh1", onRefresh: { log.add("saved \($0.refreshToken)") })
        let refresh: TVSignIn.Refresh = { token in
            log.add("sent \(token)")
            try await Task.sleep(for: .milliseconds(30))
            return Self.pair(2)
        }
        let tokens = try await withThrowingTaskGroup(of: String?.self) { group in
            for _ in 0..<6 { group.addTask { try await signIn.renewed(after: "access1", using: refresh) } }
            return try await group.reduce(into: []) { $0.append($1) }
        }
        XCTAssertEqual(tokens, Array(repeating: "access2", count: 6))
        // A request that started with the old token and failed late must not spend the new one.
        let late = try await signIn.renewed(after: "access1", using: refresh)
        XCTAssertEqual(late, "access2")
        XCTAssertEqual(log.all, ["sent refresh1", "saved refresh2"])
    }

    func testLeavingAScreenKeepsTheRotatedToken() async throws {
        let log = Log()
        let signIn = TVSignIn(access: "access1", refreshToken: "refresh1", onRefresh: { log.add("saved \($0.refreshToken)") })
        let refresh: TVSignIn.Refresh = { _ in
            log.add("sent")
            try await Task.sleep(for: .milliseconds(60))
            return Self.pair(2)
        }
        let screen = Task { try await signIn.renewed(after: "access1", using: refresh) }
        while log.all.isEmpty { try await Task.sleep(for: .milliseconds(2)) }
        screen.cancel()
        let next = try await signIn.renewed(after: "access1", using: refresh)
        XCTAssertEqual(next, "access2")
        XCTAssertEqual(log.all, ["sent", "saved refresh2"])
    }

    func testAnOutageKeepsTheLoginAndARefusalEndsIt() async throws {
        let log = Log()
        let signIn = TVSignIn(access: "access1", refreshToken: "refresh1", onEnded: { log.add("ended") })
        do {
            _ = try await signIn.renewed(after: "access1", using: { _ in throw URLError(.cannotConnectToHost) })
            XCTFail("expected the outage")
        } catch is URLError {}
        XCTAssertEqual(signIn.accessToken, "access1")
        XCTAssertEqual(log.all, [])
        let ended = try await signIn.renewed(after: "access1", using: { _ in
            throw PrismTVError.httpError(status: 401, body: "")
        })
        XCTAssertNil(ended)
        XCTAssertNil(signIn.accessToken)
        XCTAssertEqual(log.all, ["ended"])
    }
}

@MainActor
final class TVLongPlayLiveTests: XCTestCase {
    /// The worker's tokens last ten seconds here, so a 24 s film outlives the first two.
    func testFilmAndLibraryOutliveTheAccessToken() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["PRISM_LIVE_WORKER_URL"].flatMap(URL.init(string:)),
              let raw = env["PRISM_LIVE_TV_AUTH"]?.data(using: .utf8), let movies = env["PRISM_LIVE_TV_MOVIES"]
        else { throw XCTSkip("run_phase7_apple_tv_e2e.py") }
        let auth = try JSONDecoder().decode(TVAuthResponse.self, from: raw)
        let client = PrismTVClient(baseURL: base)
        var saved: [TVAuthResponse] = []
        var ended = 0
        client.use(auth, onRefresh: { next in DispatchQueue.main.async { saved.append(next) } },
                   onEnded: { DispatchQueue.main.async { ended += 1 } })
        let loopback = LoopbackDecryptServer()
        defer { loopback.stop() }
        // The conversion and the original file.
        for (movie, delivery) in zip(movies.components(separatedBy: ",").suffix(2), ["worker_hls", "worker_stream"]) {
            let refreshes = saved.count
            let playback = TVPlayback(client: client, loopback: loopback, itemId: movie)
            playback.player.isMuted = true
            await playback.start(at: 0)
            let session = try XCTUnwrap(playback.session)
            XCTAssertEqual(session.delivery, delivery)
            var last: Int64 = 0
            let began = ContinuousClock.now
            while last < 21_000 {
                if let error = playback.errorMessage { return XCTFail("\(delivery) stopped at \(last) ms: \(error)") }
                guard ContinuousClock.now - began < .seconds(120) else { return XCTFail("\(delivery) stalled at \(last) ms") }
                try await Task.sleep(for: .milliseconds(100))
                let position = playback.positionMs ?? 0
                XCTAssertGreaterThanOrEqual(position, last)
                last = position
            }
            XCTAssertEqual(playback.session?.sessionId, session.sessionId)
            XCTAssertGreaterThan(saved.count, refreshes)
            // A paused seek back needs data long after the opening token expired.
            playback.player.pause()
            let sought = await playback.player.seek(to: CMTime(value: 2, timescale: 1), toleranceBefore: .zero, toleranceAfter: .zero)
            XCTAssertTrue(sought)
            XCTAssertNil(playback.errorMessage)
            await playback.stop().value
            let progress = try await client.itemDetail(id: movie).summary.progress
            XCTAssertEqual(try XCTUnwrap(progress).positionMs, 2_000, accuracy: 120)
            print("TV \(delivery) reached \(last) ms with \(saved.count - refreshes) token refreshes and one session")
        }

        // Pause a conversion until the worker clears it, as during dinner. Play continues it.
        if let minutes = env["PRISM_LIVE_TV_IDLE_MINUTES"].flatMap(Double.init) {
            let movie = movies.components(separatedBy: ",")[1]
            let playback = TVPlayback(client: client, loopback: loopback, itemId: movie)
            playback.player.isMuted = true
            await playback.start(at: 0)
            let first = try XCTUnwrap(playback.session)
            XCTAssertEqual(first.delivery, "worker_hls")
            while (playback.positionMs ?? 0) < 4_000 { try await Task.sleep(for: .milliseconds(50)) }
            playback.player.pause()
            let at = try XCTUnwrap(playback.positionMs)
            try await Task.sleep(for: .seconds(minutes * 60 + 60))
            XCTAssertEqual(playback.session?.sessionId, first.sessionId, "a paused player reopened by itself")
            let cleared = await client.conversionStatus(try XCTUnwrap(first.nativeHlsUrl))
            XCTAssertEqual(cleared, 410)
            let resumed = ContinuousClock.now
            playback.player.play()
            let deadline = resumed + .seconds(60)
            while playback.session?.sessionId == first.sessionId || !playback.ready || (playback.positionMs ?? 0) < at + 1_500 {
                if let error = playback.errorMessage { return XCTFail(error) }
                guard ContinuousClock.now < deadline else {
                    let player = playback.player
                    let wait = player.reasonForWaitingToPlay?.rawValue ?? "none"
                    let buffered = player.currentItem?.loadedTimeRanges.map { $0.timeRangeValue.duration.seconds } ?? []
                    return XCTFail("Stuck at \(playback.positionMs ?? -1) ms, original session \(playback.session?.sessionId == first.sessionId), "
                        + "ready \(playback.ready), rate \(player.rate), wait \(wait), buffered seconds \(buffered)")
                }
                try await Task.sleep(for: .milliseconds(50))
            }
            let next = try XCTUnwrap(playback.session)
            XCTAssertEqual(next.mediaFileId, first.mediaFileId)
            let reached = try XCTUnwrap(playback.positionMs)
            XCTAssertLessThan(reached, at + Int64((ContinuousClock.now - resumed) / .milliseconds(1)) + 200)
            print("TV continued at \(at) ms after its conversion was cleared")

            // Stopped from the dashboard: say so instead of starting again.
            try await client.stopConversion(next.sessionId)
            let stopped = await client.conversionStatus(try XCTUnwrap(next.nativeHlsUrl))
            XCTAssertEqual(stopped, 404)
            await playback.stop().value
        }

        // Home loads two lists at once. Let the token lapse first: they must share one refresh.
        try await Task.sleep(for: .seconds(11))
        let before = saved.count
        async let home = client.watchHome()
        async let collections = client.collections()
        let (films, _) = try await (home, collections)
        XCTAssertFalse(films.recentMovies.isEmpty)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(saved.count, before + 1)

        // Relaunching with the last saved pair works. After sign-out the login ends for good.
        let relaunched = PrismTVClient(baseURL: base)
        relaunched.use(try XCTUnwrap(saved.last), onRefresh: { _ in }, onEnded: { DispatchQueue.main.async { ended += 1 } })
        _ = try await relaunched.watchHome()
        try await relaunched.logout()
        do {
            _ = try await relaunched.watchHome()
            XCTFail("a signed-out TV loaded Home")
        } catch PrismTVError.httpError(let status, _) {
            XCTAssertEqual(status, 401)
        }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(ended, 1)
        XCTAssertNil(relaunched.accessToken)
    }
}
