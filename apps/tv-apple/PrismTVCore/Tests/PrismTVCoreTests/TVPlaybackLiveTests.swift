import AVFoundation
import PrismNativeCore
@testable import PrismTVCore
import XCTest

@MainActor
final class TVPlaybackLiveTests: XCTestCase {
    func testResumeAndSkip() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["PRISM_LIVE_WORKER_URL"].flatMap(URL.init(string:)),
              let token = env["PRISM_LIVE_ACCESS_TOKEN"], let movies = env["PRISM_LIVE_TV_MOVIES"]
        else { throw XCTSkip("run_phase7_apple_tv_e2e.py") }
        let client = PrismTVClient(baseURL: base, accessToken: token)
        let loopback = LoopbackDecryptServer()
        defer { loopback.stop() }
        let ids = movies.components(separatedBy: ",")
        XCTAssertEqual(ids.count, 3)
        try await resumeWhileGrowing(client, loopback, movie: ids[1])
        for (index, movie) in ids.enumerated() {
            let before = Date()
            let playback = TVPlayback(client: client, loopback: loopback, itemId: movie)
            let player = playback.player
            player.isMuted = true
            await playback.start(at: 7_330)
            let session = try XCTUnwrap(playback.session)
            XCTAssertEqual(session.delivery, index == 2 ? "worker_stream" : "worker_hls")
            switch index {
            case 0: XCTAssertEqual(session.streamStartMs, 7_330)
            case 1: XCTAssertEqual(try XCTUnwrap(session.streamStartMs), 6_000, accuracy: 80)
            default: XCTAssertNil(session.streamStartMs)
            }
            let item = try XCTUnwrap(player.currentItem)
            let output = AVPlayerItemVideoOutput(pixelBufferAttributes: [
                kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA
            ])
            item.add(output)
            try await wait("first frame", playback) {
                guard playback.ready else { return false }
                // The red corner lasts under a second. Hold it until it is read.
                player.pause()
                guard let pixels = output.copyPixelBuffer(
                    forItemTime: player.currentTime(), itemTimeForDisplay: nil
                ) else { return false }
                CVPixelBufferLockBaseAddress(pixels, .readOnly)
                defer { CVPixelBufferUnlockBaseAddress(pixels, .readOnly) }
                guard CVPixelBufferGetWidth(pixels) > 35, CVPixelBufferGetHeight(pixels) > 35,
                      let address = CVPixelBufferGetBaseAddress(pixels) else { return false }
                let bytes = address.assumingMemoryBound(to: UInt8.self)
                let i = 35 * CVPixelBufferGetBytesPerRow(pixels) + 35 * 4
                print("TV offset \(session.streamStartMs ?? 0) ms, clock \(player.currentTime().seconds) s, first frame RGB \(bytes[i + 2]),\(bytes[i + 1]),\(bytes[i])")
                XCTAssertGreaterThan(bytes[i + 2], 200)
                XCTAssertLessThan(bytes[i + 1], 40)
                XCTAssertLessThan(bytes[i], 40)
                return true
            }
            let held = try XCTUnwrap(playback.positionMs), resumed = ContinuousClock.now
            player.play()
            try await wait("intro on the file clock", playback) {
                playback.activeSkip?.markerType == "intro" && (playback.positionMs ?? 0) > 7_550
            }
            player.pause()
            let played = Int64((ContinuousClock.now - resumed) / .milliseconds(1))
            XCTAssertLessThan(try XCTUnwrap(playback.positionMs), held + played + 200)
            await playback.skip()
            try await wait("paused seek to end of intro", playback) {
                playback.ready && abs((playback.positionMs ?? 0) - 11_000) < 120
            }
            XCTAssertEqual(player.rate, 0)
            XCTAssertNil(playback.activeSkip)
            let final = try XCTUnwrap(playback.session)
            XCTAssertEqual(final.mediaFileId, session.mediaFileId)
            print("skip to \(playback.positionMs ?? -1) ms, reopened: \(final.sessionId != session.sessionId)")
            // Closing cannot borrow a different login from the store. A delayed
            // older heartbeat must not rewind the position saved on exit.
            client.accessToken = nil
            await playback.stop().value
            client.accessToken = token
            try await client.updateProgress(itemId: movie, positionMs: 1_000, durationMs: 24_000, at: before)
            let detail = try await client.itemDetail(id: movie)
            XCTAssertEqual(try XCTUnwrap(detail.summary.progress).positionMs, 11_000, accuracy: 120)
            XCTAssertNil(player.currentItem)
            for path in Set([session.nativeHlsUrl, final.nativeHlsUrl].compactMap({ $0 })) {
                let request = URLRequest(url: base.appendingPathComponent(path), cachePolicy: .reloadIgnoringLocalCacheData)
                let (_, response) = try await URLSession.shared.data(for: request)
                XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 404)
            }
        }
    }

    /// The remux starts on a keyframe at four seconds. Even a small seek
    /// past it can make AVPlayer wait for the entire paced conversion.
    private func resumeWhileGrowing(_ client: PrismTVClient, _ loopback: LoopbackDecryptServer, movie: String) async throws {
        let playback = TVPlayback(client: client, loopback: loopback, itemId: movie)
        playback.player.isMuted = true
        let began = ContinuousClock.now
        await playback.start(at: 4_052)
        let first = try XCTUnwrap(playback.session)
        XCTAssertEqual(first.streamStartMs, 4_000)
        try await wait("motion after the keyframe", playback) {
            playback.ready && (playback.positionMs ?? 0) >= 5_552
        }
        let elapsed = ContinuousClock.now - began
        XCTAssertLessThan(try XCTUnwrap(playback.positionMs), 4_052 + Int64(elapsed / .milliseconds(1)) + 200)
        XCTAssertEqual(playback.session?.sessionId, first.sessionId)
        let url = client.baseURL.appendingPathComponent(try XCTUnwrap(first.nativeHlsUrl))
        let (data, response) = try await URLSession.shared.data(for: URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
        await playback.stop().value
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        let playlist = String(decoding: data, as: UTF8.self)
        XCTAssertTrue(playlist.contains("#EXTINF:"))
        XCTAssertFalse(playlist.contains("#EXT-X-ENDLIST"), "waited for the entire conversion")
        print("TV played 1.5 s from 4052 ms in \(elapsed)")
    }

    private func wait(_ what: String, _ playback: TVPlayback, until ready: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(60)
        while !ready() {
            if let error = playback.errorMessage { throw Failure(message: error) }
            guard ContinuousClock.now < deadline else { throw Failure(message: "Timed out waiting for \(what) at \(playback.positionMs ?? -1)") }
            try await Task.sleep(for: .milliseconds(15))
        }
    }

    private struct Failure: Error {
        let message: String
    }
}
