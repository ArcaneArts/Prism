import AVFoundation
import Foundation
@testable import PrismNativeCore
import XCTest

final class CarPlaybackLiveTests: XCTestCase {
    @MainActor
    func testConvertedAudioOnCompanionSession() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["PRISM_LIVE_WORKER_URL"].flatMap(URL.init(string:)),
              let token = env["PRISM_LIVE_ACCESS_TOKEN"], let track = env["PRISM_LIVE_TRACK"],
              let direct = env["PRISM_LIVE_DIRECT_TRACK"], let result = env["PRISM_LIVE_RESULT"]
        else { throw XCTSkip("run by tests/e2e/run_phase7_car_e2e.py") }
        let session = CarSession(baseURL: base, accessToken: token, deviceId: "car-live")
        let client = CarPlaybackClient(session: { session }, loopback: LoopbackDecryptServer())
        let audio = CarAudioPlayer(client: client)
        audio.player.isMuted = true
        defer { audio.stop() }
        var failure: Error?
        var ended = 0
        var positioned = 0
        audio.onError = { failure = $0 }
        audio.onEnd = { ended += 1 }
        audio.onPositioned = { positioned += 1 }
        func wait(line: UInt = #line, _ condition: () -> Bool) async throws {
            let deadline = Date().addingTimeInterval(15)
            while !condition() {
                if let failure { throw failure }
                guard Date() < deadline else {
                    XCTFail("Playback timed out after \(positioned) positions", line: line)
                    throw URLError(.timedOut)
                }
                try await Task.sleep(nanoseconds: 50_000_000)
            }
        }
        func checkLink(_ source: CarSource, active: Bool) async throws {
            let request = URLRequest(url: source.url, cachePolicy: .reloadIgnoringLocalCacheData)
            let (_, response) = try await URLSession.shared.prismData(for: request)
            let code = try XCTUnwrap((response as? HTTPURLResponse)?.statusCode)
            XCTAssertTrue(active ? code == 200 : [401, 403, 404].contains(code), "HTTP \(code)")
        }

        audio.load(itemId: track, startPositionMs: 8_000)
        try await wait { positioned == 1 && audio.player.currentTime().seconds >= 0.5 }
        let first = try XCTUnwrap(audio.source)
        XCTAssertEqual(first.delivery, "worker_hls")
        XCTAssertEqual(first.streamStartMs, 8_000)
        XCTAssertEqual(audio.player.currentItem?.status, .readyToPlay)
        XCTAssertEqual(try XCTUnwrap(audio.durationMs), 24_000, accuracy: 100)
        audio.setPlaying(false)
        let saved = audio.positionMs
        XCTAssertTrue((8_480...10_000).contains(saved), "resumed at \(saved) ms")
        try await client.reportProgress(itemId: track, positionMs: saved, durationMs: audio.durationMs,
                                        playbackRate: 1, completed: false)
        try await checkLink(first, active: true)

        let stale = try XCTUnwrap(audio.player.currentItem)
        audio.seek(to: 3_250)
        try await wait { positioned == 2 }
        let second = try XCTUnwrap(audio.source)
        XCTAssertEqual(second.streamStartMs, 3_250)
        XCTAssertEqual(second.mediaFileId, first.mediaFileId)
        XCTAssertEqual(audio.positionMs, 3_250, accuracy: 100)
        XCTAssertEqual(audio.player.rate, 0)
        try await checkLink(first, active: false)
        NotificationCenter.default.post(name: .AVPlayerItemDidPlayToEndTime, object: stale)
        XCTAssertEqual(ended, 0)
        audio.seek(to: 22_500)
        try await wait { positioned == 3 }
        XCTAssertEqual(audio.positionMs, 22_500, accuracy: 150)
        let tail = try XCTUnwrap(audio.source)
        audio.setPlaying(true)
        try await wait { ended == 1 }
        await audio.stop().value
        try await checkLink(tail, active: false)

        audio.load(itemId: track, startPositionMs: 4_000)
        audio.load(itemId: track, startPositionMs: 6_000)
        audio.load(itemId: track, startPositionMs: 0)
        try await wait { positioned == 4 && audio.positionMs > 300 }
        let last = try XCTUnwrap(audio.source)
        XCTAssertEqual(last.streamStartMs, 0)
        await audio.stop().value
        try await checkLink(last, active: false)

        audio.load(itemId: direct, startPositionMs: 5_000)
        try await wait { positioned == 5 && audio.positionMs >= 5_300 }
        XCTAssertEqual(audio.source?.delivery, "worker_stream")
        XCTAssertLessThan(audio.positionMs, 7_000)
        let local = try XCTUnwrap(audio.source)
        audio.load(itemId: track, startPositionMs: 1_250)
        try await wait { positioned == 6 }
        try await checkLink(local, active: false)
        let failed = try XCTUnwrap(audio.source)
        NotificationCenter.default.post(name: .AVPlayerItemFailedToPlayToEndTime, object: audio.player.currentItem)
        XCTAssertEqual(failure as? CarPlaybackError, .cannotPlay)
        XCTAssertNil(audio.player.currentItem)
        await audio.stop().value
        try await checkLink(failed, active: false)

        let revoked = try await client.open(itemId: track, startPositionMs: 0)
        try await checkLink(revoked, active: true)
        var logout = URLRequest(url: base.appendingPathComponent("api/v1/auth/logout"))
        logout.httpMethod = "POST"
        logout.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        let (_, response) = try await URLSession.shared.prismData(for: logout)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 204)
        try await checkLink(revoked, active: false)
        try String(saved).write(toFile: result, atomically: true, encoding: .utf8)
    }
}
