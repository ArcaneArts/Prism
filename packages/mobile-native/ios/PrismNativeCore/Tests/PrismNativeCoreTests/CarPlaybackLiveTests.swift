import AVFoundation
import Foundation
@testable import PrismNativeCore
import XCTest

private func revoke(_ session: CarSession) async throws {
    var logout = URLRequest(url: session.baseURL.appendingPathComponent("api/v1/auth/logout"))
    logout.httpMethod = "POST"
    logout.setValue("Bearer \(session.accessToken)", forHTTPHeaderField: "Authorization")
    let (_, response) = try await URLSession.shared.prismData(for: logout)
    XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 204)
}

final class CarRawPlaybackLiveTests: XCTestCase {
    func testDistantRangeAfterExpiry() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["PRISM_LIVE_WORKER_URL"].flatMap(URL.init(string:)),
              let token = env["PRISM_LIVE_ACCESS_TOKEN"], let track = env["PRISM_LIVE_RAW_TRACK"],
              let result = env["PRISM_LIVE_RESULT"] else { throw XCTSkip("run_phase7_car_e2e.py --s3") }
        let session = CarSession(baseURL: base, accessToken: token, deviceId: "car-ios")
        let server = LoopbackDecryptServer()
        defer { server.stop() }
        let client = CarPlaybackClient(session: { session }, loopback: server)
        let source = try await client.open(itemId: track, startPositionMs: 5_000)
        XCTAssertEqual(source.delivery, "s3_direct")
        XCTAssertEqual(source.url.host, "127.0.0.1")
        func range(_ start: Int, status: Int) async throws -> Data {
            var request = URLRequest(url: source.url, cachePolicy: .reloadIgnoringLocalCacheData)
            request.setValue("bytes=\(start)-\(start + 63)", forHTTPHeaderField: "Range")
            let (bytes, response) = try await URLSession.shared.prismData(for: request)
            let http = try XCTUnwrap(response as? HTTPURLResponse)
            XCTAssertEqual(http.statusCode, status)
            if status == 206 {
                XCTAssertEqual(bytes.count, 64)
                XCTAssertEqual(response.mimeType, "audio/mpeg")
            }
            return bytes
        }
        var bytes = try await range(1024, status: 206)
        try await Task.sleep(nanoseconds: 11_000_000_000)
        bytes.append(try await range(2_500_000, status: 206))
        let asset = AVURLAsset(url: source.url)
        let duration = try await asset.load(.duration)
        XCTAssertEqual(duration.seconds, 150, accuracy: 0.2)
        try await revoke(session)
        try await Task.sleep(nanoseconds: 11_000_000_000)
        _ = try await range(1_500_000, status: 502)
        await client.close(source)
        _ = try await range(1024, status: 404)
        try bytes.write(to: URL(fileURLWithPath: result))
    }
}

final class CarEncryptedPlaybackLiveTests: XCTestCase {
    @MainActor
    func testEncryptedTrackAndVaultCopy() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["PRISM_LIVE_WORKER_URL"].flatMap(URL.init(string:)),
              let token = env["PRISM_LIVE_ACCESS_TOKEN"], let device = env["PRISM_LIVE_DEVICE_ID"],
              let track = env["PRISM_LIVE_TRACK"], let downloaded = env["PRISM_LIVE_VAULT_TRACK"],
              let dir = env["PRISM_LIVE_DIR"].map(URL.init(fileURLWithPath:)), let result = env["PRISM_LIVE_RESULT"]
        else { throw XCTSkip("run by tests/e2e/run_phase5_web_e2e.py (offline_sync)") }
        let session = CarSession(baseURL: base, accessToken: token, deviceId: device)
        let vault = OfflineVault(directory: dir.appendingPathComponent("vault"))
        var readings: [String: [String: Any]] = [:]
        for item in [track, downloaded] {
            let vaultHit = item == downloaded ? expectation(description: "read synced copy") : nil
            vaultHit?.assertForOverFulfill = false
            let server = LoopbackDecryptServer(vaultLookup: { params in
                guard let vaultHit else { return nil }
                let copy = vault.existingCopy(for: params)
                XCTAssertNotNil(copy)
                if copy != nil { vaultHit.fulfill() }
                return copy
            })
            defer { server.stop() }
            let audio = CarAudioPlayer(client: CarPlaybackClient(session: { session }, loopback: server))
            audio.player.isMuted = true
            defer { audio.stop() }
            var failure: Error?
            audio.onError = { failure = $0 }
            let began = Date()
            audio.load(itemId: item, startPositionMs: 5_000)
            let deadline = Date().addingTimeInterval(60)
            while audio.positionMs < 5_500 {
                if let failure { throw failure }
                guard Date() < deadline else { throw URLError(.timedOut) }
                try await Task.sleep(nanoseconds: 50_000_000)
            }
            audio.setPlaying(false)
            let source = try XCTUnwrap(audio.source)
            XCTAssertEqual(source.delivery, "s3_direct")
            XCTAssertEqual(source.url.host, "127.0.0.1")
            XCTAssertEqual(audio.player.currentItem?.status, .readyToPlay)
            XCTAssertLessThan(Double(audio.positionMs), 5_100 + 1_000 * Date().timeIntervalSince(began))
            if let vaultHit { await fulfillment(of: [vaultHit], timeout: 1) }
            var request = URLRequest(url: source.url, cachePolicy: .reloadIgnoringLocalCacheData)
            request.setValue("bytes=1024-1087", forHTTPHeaderField: "Range")
            let (bytes, response) = try await URLSession.shared.prismData(for: request)
            XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 206)
            XCTAssertEqual(response.mimeType, "audio/mpeg")
            readings[item] = ["positionMs": audio.positionMs, "range": bytes.map { String(format: "%02x", $0) }.joined()]
            if item == track {
                try await Task.sleep(nanoseconds: 11_000_000_000)
                let (afterPause, renewed) = try await URLSession.shared.prismData(for: request)
                XCTAssertEqual((renewed as? HTTPURLResponse)?.statusCode, 206)
                XCTAssertTrue(afterPause == bytes, "range changed after link expiry")
                audio.seek(to: 22_000)
                audio.setPlaying(true)
                let resumedBy = Date().addingTimeInterval(60)
                while audio.positionMs < 22_300 {
                    if let failure { throw failure }
                    guard Date() < resumedBy else { throw URLError(.timedOut) }
                    try await Task.sleep(nanoseconds: 50_000_000)
                }
                XCTAssertEqual(audio.source?.url, source.url)
                readings[item]?["resumedMs"] = audio.positionMs
            }
            await audio.stop().value
            let (_, retired) = try await URLSession.shared.prismData(for: request)
            XCTAssertEqual((retired as? HTTPURLResponse)?.statusCode, 404)
        }
        try JSONSerialization.data(withJSONObject: readings).write(to: URL(fileURLWithPath: result))
    }
}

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
            let deadline = Date().addingTimeInterval(60)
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

        let began = Date()
        audio.load(itemId: track, startPositionMs: 8_000)
        try await wait { positioned == 1 && audio.player.currentTime().seconds >= 0.5 }
        let first = try XCTUnwrap(audio.source)
        XCTAssertEqual(first.delivery, "worker_hls")
        XCTAssertEqual(first.streamStartMs, 8_000)
        XCTAssertEqual(audio.player.currentItem?.status, .readyToPlay)
        XCTAssertEqual(try XCTUnwrap(audio.durationMs), 24_000, accuracy: 100)
        audio.setPlaying(false)
        let saved = audio.positionMs
        XCTAssertGreaterThanOrEqual(saved, 8_480)
        XCTAssertLessThan(Double(saved), 8_100 + 1_000 * Date().timeIntervalSince(began))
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
        try await revoke(session)
        try await checkLink(revoked, active: false)
        try String(saved).write(toFile: result, atomically: true, encoding: .utf8)
    }
}
