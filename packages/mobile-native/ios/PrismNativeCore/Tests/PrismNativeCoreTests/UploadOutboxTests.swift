import Foundation
@testable import PrismNativeCore
import XCTest

final class UploadOutboxTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("prism-outbox-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: root)
    }

    private func upload(_ size: Int, sealing: OutgoingUpload.Sealing? = nil) throws -> OutgoingUpload {
        try OutgoingUpload(
            uploadId: UUID().uuidString, baseURL: URL(string: "http://worker")!, linkKey: "me", name: "Song.flac",
            size: UInt64(size), partBytes: 1000, directS3: false, sealing: sealing)
    }

    private func put(_ body: Data, to url: URL) async throws -> Int {
        var request = URLRequest(url: url)
        request.httpMethod = "PUT"
        request.httpBody = body
        let (_, response) = try await URLSession.shared.prismData(for: request)
        return (response as! HTTPURLResponse).statusCode
    }

    func testThePageHandsAFileOverOnce() async throws {
        let outbox = UploadOutbox(directory: root.appendingPathComponent("outbox"))
        let server = LoopbackDecryptServer()
        try await server.start()
        defer { server.stop() }
        let body = Data((0 ..< 3_000_000).map { UInt8(truncatingIfNeeded: $0 &* 31 >> 3) })
        let item = try upload(body.count)
        let url = try server.receive(into: outbox.incoming(item), size: item.size) { try outbox.add(item) }

        XCTAssertTrue(outbox.list().isEmpty, "nothing to send before the file is here")
        let first = try await put(body, to: url)
        XCTAssertEqual(first, 204)
        XCTAssertEqual(outbox.list(), [item])
        XCTAssertEqual(try Data(contentsOf: outbox.file(item.uploadId)), body)
        let second = try await put(body, to: url)
        XCTAssertEqual(second, 404, "the address works once")

        let short = try upload(10)
        let other = try server.receive(into: outbox.incoming(short), size: short.size) { XCTFail("a wrong size was accepted") }
        let refused = try await put(Data(count: 9), to: other)
        XCTAssertEqual(refused, 400)

        let empty = try upload(0)
        let status = try await put(Data(), to: server.receive(into: outbox.incoming(empty), size: 0) { try outbox.add(empty) })
        XCTAssertEqual(status, 204)
        XCTAssertEqual(outbox.list().count, 2)
        outbox.remove(item.uploadId.lowercased())
        XCTAssertEqual(outbox.list(), [empty])
        XCTAssertFalse(FileManager.default.fileExists(atPath: outbox.file(item.uploadId).path))
    }

    func testRefusalsReachThePageWhileALargeUploadIsStillInFlight() async throws {
        let server = LoopbackDecryptServer()
        try await server.start()
        defer { server.stop() }
        let file = root.appendingPathComponent("rejected")
        let body = Data(count: 3_000_000)
        let url = try server.receive(into: file, size: 1) { XCTFail("unexpected handoff") }
        var statuses: [Int] = []
        try await withThrowingTaskGroup(of: Int.self) { requests in
            for _ in 0..<8 {
                requests.addTask { try await self.put(body, to: url) }
            }
            for try await status in requests { statuses.append(status) }
        }
        XCTAssertEqual(statuses.sorted(), [400] + Array(repeating: 404, count: 7))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    func testWaitsForItsOwnLoginAndKeepsARefusalUntilItIsRetried() async throws {
        let outbox = UploadOutbox(directory: root)
        let item = try upload(2500)
        try Data(count: 2500).write(to: outbox.incoming(item))
        try outbox.add(item)
        for other in [nil, CarSession(baseURL: item.baseURL, accessToken: "t", deviceId: nil, linkKey: "someone else")] {
            let outcome = await UploadEngine(outbox: outbox, session: { other }).run()
            XCTAssertEqual(outcome, .again)
            XCTAssertEqual(outbox.list(), [item])
        }
        try FileManager.default.removeItem(at: outbox.file(item.uploadId))
        let engine = UploadEngine(outbox: outbox, session: { nil })
        let outcome = await engine.run()
        XCTAssertEqual(outcome, .idle)
        XCTAssertEqual(outbox.list().first?.refusal, "This file is gone from the device. Add it again.")
        try outbox.retry(item.uploadId)
        XCTAssertNil(outbox.list().first?.refusal)

        let half = try outbox.incoming(upload(5))
        try Data(count: 2).write(to: half)
        outbox.sweep()
        XCTAssertFalse(FileManager.default.fileExists(atPath: half.path))
        XCTAssertEqual(outbox.list().count, 1)
        outbox.sweep(now: Date().addingTimeInterval(49 * 3600))
        XCTAssertTrue(outbox.list().isEmpty)
    }
}
