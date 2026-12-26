import AVFoundation
import Network
import PrismNativeCore
@testable import PrismTVCore
import XCTest

/// What the player does when its stream breaks, against a scripted worker and a real AVPlayer.
@MainActor
final class TVRecoveryTests: XCTestCase {
    private var worker: ScriptedWorker!
    private var playback: TVPlayback!

    override func setUp() async throws {
        worker = try await ScriptedWorker()
    }

    override func tearDown() async throws {
        if let playback { await playback.stop().value }
        worker.cut()
    }

    private func start(at startMs: Int64 = 0) async throws {
        let client = PrismTVClient(baseURL: worker.url, accessToken: "token")
        playback = TVPlayback(client: client, loopback: LoopbackDecryptServer(), itemId: "film")
        playback.player.isMuted = true
        await playback.start(at: startMs)
        showPicture()
    }

    /// Without somewhere to show its picture, AVPlayer doesn't play an item as it does on a TV.
    private func showPicture() {
        guard let item = playback.player.currentItem, item.outputs.isEmpty else { return }
        item.add(AVPlayerItemVideoOutput(pixelBufferAttributes: nil))
    }

    private func wait(_ what: String, seconds: Int = 90, until done: () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(seconds)
        while !done() {
            showPicture()
            guard ContinuousClock.now < deadline else {
                let waiting = playback.player.reasonForWaitingToPlay?.rawValue ?? "none"
                throw Failure(message: "Timed out waiting for \(what) at \(playback.positionMs ?? -1) ms, sessions \(worker.sessions.count), wait \(waiting), error \(playback.errorMessage ?? "none")")
            }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    private struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    private func tell(_ name: Notification.Name) throws {
        NotificationCenter.default.post(name: name, object: try XCTUnwrap(playback.player.currentItem))
    }

    // MARK: Conversions

    func testAFailureDuringTheCheckOfAStoppedConversionIsShown() async throws {
        for answer in [404, nil] {
            worker.delivery = "worker_hls"
            worker.playerWaits = true
            worker.holdChecks = true
            try await start(at: 5_000)
            playback.patience = .seconds(1)
            let checks = worker.checks
            try tell(.AVPlayerItemPlaybackStalled)
            try await wait("the check") { worker.checks > checks }
            try tell(.AVPlayerItemFailedToPlayToEndTime)
            try await Task.sleep(for: .milliseconds(200))
            XCTAssertNil(playback.errorMessage)
            worker.answerChecks(answer)
            // Left alone, AVPlayer fails by itself after about 20 seconds, which would hide a lost failure.
            try await wait("the error after \(answer.map(String.init) ?? "no answer")", seconds: 10) { playback.errorMessage != nil }
            XCTAssertNil(playback.player.currentItem)
        }
    }

    func testAFailureDuringTheCheckOfAClearedConversionContinuesItOnce() async throws {
        worker.delivery = "worker_hls"
        worker.playerWaits = true
        worker.holdChecks = true
        try await start(at: 5_000)
        try tell(.AVPlayerItemPlaybackStalled)
        try await wait("the check") { worker.checks > 0 }
        try tell(.AVPlayerItemFailedToPlayToEndTime)
        worker.answerChecks(410)
        try await wait("a new conversion") { worker.sessions.count == 2 && playback.session != nil }
        XCTAssertEqual(worker.sessions[1].start, 5_000)
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(worker.sessions.count, 2)
        XCTAssertNil(playback.errorMessage)
    }

    func testAConversionLostWhilePausedReopensPaused() async throws {
        worker.delivery = "worker_hls"
        try await start()
        try await wait("playback") { (playback.positionMs ?? 0) > 1_500 }
        playback.player.pause()
        try await Task.sleep(for: .milliseconds(300))
        let paused = try XCTUnwrap(playback.positionMs)
        // The worker restarted. AVPlayer still refreshes the growing playlist, and gives up on it.
        worker.refuseLinks()
        try await wait("a new conversion") { worker.sessions.count == 2 && playback.ready }
        for _ in 0..<20 {
            XCTAssertEqual(playback.player.rate, 0, "the film plays while the viewer has it paused")
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTAssertEqual(Double(try XCTUnwrap(playback.positionMs)), Double(paused), accuracy: 600)
        playback.player.play()
        try await wait("playback after the pause") { (playback.positionMs ?? 0) > paused + 1_500 }
    }

    func testAConversionLostWhilePlayingPlaysOn() async throws {
        worker.delivery = "worker_hls"
        try await start()
        try await wait("playback") { (playback.positionMs ?? 0) > 1_500 }
        worker.refuseLinks()
        try await wait("a new conversion") { worker.sessions.count == 2 && playback.ready }
        let reopened = try XCTUnwrap(worker.sessions[1].start)
        XCTAssertGreaterThan(reopened, 1_400)
        try await wait("playback in the new conversion") { (playback.positionMs ?? 0) > reopened + 1_500 }
        XCTAssertNil(playback.errorMessage)
    }

    // MARK: Files

    /// Plays the paced file until the worker is gone and the buffer has run out.
    private func loseTheWorker() async throws -> Int64 {
        try await start()
        try await wait("playback") { (playback.positionMs ?? 0) > 1_000 }
        worker.cut()
        try await wait("the buffer to run out") { playback.player.timeControlStatus == .waitingToPlayAtSpecifiedRate }
        return try XCTUnwrap(playback.positionMs)
    }

    func testAFilePlaysOnWhenTheWorkerIsBack() async throws {
        let stalled = try await loseTheWorker()
        try await Task.sleep(for: .seconds(3))
        XCTAssertEqual(worker.sessions.count, 1)
        try await worker.restore()
        // AVPlayer's own single retry comes about 27 seconds after it lost the connection.
        try await wait("playback after the outage", seconds: 20) { worker.sessions.count == 2 && (playback.positionMs ?? 0) > stalled + 1_000 }
        XCTAssertEqual(worker.sessions[1].file, "file")
        XCTAssertEqual(Double(try XCTUnwrap(worker.sessions[1].start)), Double(stalled), accuracy: 600)
        XCTAssertNil(playback.errorMessage)
    }

    func testAFileWithAnExpiredLinkGetsANewOne() async throws {
        let stalled = try await loseTheWorker()
        worker.refuseLinks()
        try await worker.restore()
        try await wait("playback with a new link", seconds: 20) { worker.sessions.count == 2 && (playback.positionMs ?? 0) > stalled + 1_000 }
        XCTAssertNil(playback.errorMessage)
    }

    func testAPausedFileWaitsForTheViewer() async throws {
        let stalled = try await loseTheWorker()
        playback.player.pause()
        worker.refuseLinks()
        try await worker.restore()
        try await Task.sleep(for: .seconds(4))
        XCTAssertEqual(worker.sessions.count, 1, "a paused file reopened by itself")
        playback.player.play()
        try await wait("playback after the pause", seconds: 20) { worker.sessions.count == 2 && (playback.positionMs ?? 0) > stalled + 1_000 }
        XCTAssertNil(playback.errorMessage)
    }

    func testAFileThatFailsAgainWhereItReopenedIsReported() async throws {
        _ = try await loseTheWorker()
        worker.refuseNewLinks = true
        worker.refuseLinks()
        try await worker.restore()
        try await wait("the error") { playback.errorMessage != nil }
        XCTAssertEqual(worker.sessions.count, 2)
        XCTAssertNil(playback.player.currentItem)
    }

    func testAWorkerThatStaysAwayIsReported() async throws {
        try await start()
        playback.patience = .seconds(2)
        try await wait("playback") { (playback.positionMs ?? 0) > 1_000 }
        worker.cut()
        try await wait("the error") { playback.errorMessage != nil }
        XCTAssertEqual(worker.sessions.count, 1)
    }
}

/// Opens sessions for one synthetic film, as a paced file or a growing conversion.
private final class ScriptedWorker: @unchecked Sendable {
    struct Session {
        let start: Int64?
        let file: String?
        let opened = Date()
    }

    private struct Request {
        var method = "", path = "", range: String?, player = false, body = Data()
    }

    private let queue = DispatchQueue(label: "art.arcane.prism.tv.scripted-worker")
    private let film: Film
    private var port: NWEndpoint.Port = .any
    private var listener: NWListener?
    private var connections: [NWConnection] = []
    private var opened: [Session] = []
    private var refused = 0
    private var held: [NWConnection] = []
    private var checked = 0

    // Set before the player runs, or between its requests.
    var delivery = "worker_stream"
    /// Leave AVPlayer without an answer, so that only the test decides what its item does.
    var playerWaits = false
    var holdChecks = false
    var refuseNewLinks = false

    init() async throws {
        film = try await Film.shared.value
        try await restore()
    }

    var url: URL { URL(string: "http://127.0.0.1:\(port.rawValue)")! }
    var sessions: [Session] { queue.sync { opened } }
    var checks: Int { queue.sync { checked } }

    /// The links of every session so far stop working, as after a restart or twelve hours.
    func refuseLinks() { queue.sync { refused = opened.count } }

    func answerChecks(_ status: Int?) {
        queue.sync {
            for connection in held {
                if let status { reply(connection, status, Data()) } else { connection.cancel() }
            }
            held = []
            holdChecks = false
            if status == nil { listener?.cancel() }
        }
    }

    func cut() {
        queue.sync {
            listener?.cancel()
            listener = nil
            connections.forEach { $0.forceCancel() }
            connections = []
        }
    }

    func restore() async throws {
        let parameters = NWParameters.tcp
        parameters.allowLocalEndpointReuse = true
        parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: port)
        let listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in
            guard let self else { return }
            connections.append(connection)
            connection.start(queue: queue)
            receive(connection, Data())
        }
        try await withCheckedThrowingContinuation { (ready: CheckedContinuation<Void, Error>) in
            listener.stateUpdateHandler = { state in
                switch state {
                case .ready: ready.resume()
                case .failed(let error): ready.resume(throwing: error)
                default: return
                }
                listener.stateUpdateHandler = nil
            }
            listener.start(queue: queue)
        }
        queue.sync {
            self.listener = listener
            port = listener.port ?? .any
        }
    }

    private func receive(_ connection: NWConnection, _ before: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] data, _, _, _ in
            guard let self, let data else { return }
            let all = before + data
            guard let request = Self.parse(all) else { return receive(connection, all) }
            answer(request, connection)
        }
    }

    private static func parse(_ data: Data) -> Request? {
        guard let end = data.range(of: Data("\r\n\r\n".utf8)) else { return nil }
        let lines = String(decoding: data[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
        let first = lines[0].split(separator: " ")
        var request = Request(method: String(first[0]), path: String(first[1]))
        var length = 0
        for line in lines.dropFirst() {
            let value = line.drop { $0 != ":" }.dropFirst().trimmingCharacters(in: .whitespaces)
            switch line.prefix(while: { $0 != ":" }).lowercased() {
            case "range": request.range = value
            case "content-length": length = Int(value) ?? 0
            case "user-agent": request.player = value.contains("AppleCoreMedia")
            default: break
            }
        }
        request.body = data[end.upperBound...]
        return request.body.count < length ? nil : request
    }

    private func answer(_ request: Request, _ connection: NWConnection) {
        let parts = request.path.split(separator: "/")
        if request.path == "/api/v1/playback/session" {
            let body = (try? JSONSerialization.jsonObject(with: request.body)) as? [String: Any]
            opened.append(Session(start: (body?["start_position_ms"] as? NSNumber)?.int64Value, file: body?["media_file_id"] as? String))
            if refuseNewLinks, opened.count > 1 { refused = opened.count }
            let link = "/link/\(opened.count)"
            var session: [String: Any] = [
                "session_id": "session-\(opened.count)", "media_file_id": "file", "delivery": delivery,
                "stream_url": "/unused", "native_stream_url": "\(link)/film.mp4", "native_hls_url": "\(link)/index.m3u8",
                "duration_ms": Film.seconds * 1_000, "markers": [Any](),
            ]
            if delivery == "worker_hls" { session["stream_start_ms"] = opened.last?.start ?? 0 }
            return reply(connection, 200, try! JSONSerialization.data(withJSONObject: session))
        }
        guard parts.first == "link", let number = Int(parts[1]) else { return reply(connection, 204, Data()) }
        if !request.player {
            checked += 1
            if holdChecks { return held.append(connection) }
        } else if playerWaits {
            return
        }
        guard number > refused else { return reply(connection, 401, Data()) }
        switch parts[2] {
        case "index.m3u8":
            let playlist = film.playlist(after: Date().timeIntervalSince(opened[number - 1].opened))
            reply(connection, 200, playlist, type: "application/vnd.apple.mpegurl")
        case "film.mp4": send(film.file, request, connection)
        default: reply(connection, 200, film.segments[Int(parts[2].prefix { $0 != "." }.filter(\.isNumber)) ?? 0], type: "video/mp4")
        }
    }

    private func reply(_ connection: NWConnection, _ status: Int, _ body: Data, type: String = "application/json") {
        let head = "HTTP/1.1 \(status) Reply\r\nContent-Type: \(type)\r\nContent-Length: \(body.count)\r\nConnection: close\r\n\r\n"
        connection.send(content: Data(head.utf8) + body, completion: .contentProcessed { _ in connection.cancel() })
    }

    private func send(_ file: Data, _ request: Request, _ connection: NWConnection) {
        let bounds = (request.range ?? "bytes=0-").dropFirst("bytes=".count).split(separator: "-", omittingEmptySubsequences: false)
        let start = Int(bounds[0]) ?? 0, end = min(Int(bounds[1]) ?? .max, file.count - 1) + 1
        let head = "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: \(end - start)\r\n"
            + "Content-Range: bytes \(start)-\(end - 1)/\(file.count)\r\nConnection: close\r\n\r\n"
        connection.send(content: Data(head.utf8), completion: .contentProcessed { [weak self] error in
            if error == nil { self?.pace(file, start, end, connection) }
        })
    }

    /// About twice as fast as the film plays, so that little is buffered when the connection breaks.
    private func pace(_ file: Data, _ start: Int, _ end: Int, _ connection: NWConnection) {
        guard start < end else { return connection.cancel() }
        let next = min(end, start + file.count / (Film.seconds * 10))
        connection.send(content: file[start..<next], completion: .contentProcessed { [weak self] error in
            guard let self, error == nil else { return }
            queue.asyncAfter(deadline: .now() + .milliseconds(50)) { [weak self] in self?.pace(file, next, end, connection) }
        })
    }
}

/// Thirty silent seconds of moving noise, as an MP4 and as the segments of a conversion.
private struct Film {
    static let seconds = 30
    static let shared = Task { try await Film() }

    let file: Data
    let segments: [Data]

    private init() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("prism-tv-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let path = folder.appendingPathComponent("film.mp4")
        let writer = try AVAssetWriter(outputURL: path, fileType: .mp4)
        writer.shouldOptimizeForNetworkUse = true
        try await Self.write(writer)
        file = try Data(contentsOf: path)

        let pieces = Pieces()
        let segmenter = AVAssetWriter(contentType: .mpeg4Movie)
        segmenter.outputFileTypeProfile = .mpeg4AppleHLS
        segmenter.preferredOutputSegmentInterval = CMTime(value: 2, timescale: 1)
        segmenter.initialSegmentStartTime = .zero
        segmenter.delegate = pieces
        try await Self.write(segmenter)
        segments = pieces.all
    }

    /// A conversion starts with eight seconds and grows as fast as it plays. AVPlayer gives up on one that stops growing.
    func playlist(after elapsed: TimeInterval) -> Data {
        let ready = min(segments.count - 1, 4 + Int(elapsed / 2))
        let lines = (1...ready).map { "#EXTINF:2.0,\nseg\($0).m4s\n" }.joined()
        return Data(("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-PLAYLIST-TYPE:EVENT\n#EXT-X-MEDIA-SEQUENCE:0\n"
            + "#EXT-X-MAP:URI=\"seg0.mp4\"\n" + lines + (ready == segments.count - 1 ? "#EXT-X-ENDLIST\n" : "")).utf8)
    }

    private final class Pieces: NSObject, AVAssetWriterDelegate, @unchecked Sendable {
        private(set) var all: [Data] = []
        func assetWriter(_ writer: AVAssetWriter, didOutputSegmentData data: Data, segmentType: AVAssetSegmentType) {
            all.append(data)
        }
    }

    private static func write(_ writer: AVAssetWriter) async throws {
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 320, AVVideoHeightKey: 180,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 1_000_000, AVVideoMaxKeyFrameIntervalKey: 10, AVVideoAllowFrameReorderingKey: false,
            ],
        ])
        let frames = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: 320, kCVPixelBufferHeightKey as String: 180,
        ])
        writer.add(input)
        guard writer.startWriting() else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
        writer.startSession(atSourceTime: .zero)
        let pool = try XCTUnwrap(frames.pixelBufferPool)
        for frame in 0..<(seconds * 10) {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(2)) }
            var buffer: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer)
            let picture = try XCTUnwrap(buffer)
            CVPixelBufferLockBaseAddress(picture, [])
            arc4random_buf(CVPixelBufferGetBaseAddress(picture), CVPixelBufferGetDataSize(picture))
            CVPixelBufferUnlockBaseAddress(picture, [])
            guard frames.append(picture, withPresentationTime: CMTime(value: Int64(frame), timescale: 10)) else {
                throw writer.error ?? CocoaError(.fileWriteUnknown)
            }
        }
        input.markAsFinished()
        await writer.finishWriting()
        if let error = writer.error { throw error }
    }
}
