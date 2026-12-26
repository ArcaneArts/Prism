import Foundation
@testable import PrismNativeCore
import XCTest

/// The app's own uploads against a real worker and MinIO. `tests/e2e/run_phase7_uploads_e2e.py`
/// reserves them and checks what arrived; without its environment the test is skipped.
///
///   PRISM_LIVE_UPLOADS  a JSON file: the companion session, and each reserved upload with its file
///   PRISM_LIVE_DIR      where the outbox lives
final class UploadLiveTests: XCTestCase {
    private struct Plan: Decodable {
        struct Upload: Decodable {
            let uploadId: String, name: String, path: String
            let size: UInt64, partBytes: UInt64
            let directS3: Bool
            let sealing: OutgoingUpload.Sealing?
        }
        let worker: URL
        let token: String
        let uploads: [Upload]
    }

    func testSendsFilesInPiecesAcrossRestarts() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let path = env["PRISM_LIVE_UPLOADS"], let directory = env["PRISM_LIVE_DIR"].map(URL.init(fileURLWithPath:))
        else { throw XCTSkip("run by tests/e2e/run_phase7_uploads_e2e.py") }
        let plan = try JSONDecoder().decode(Plan.self, from: Data(contentsOf: URL(fileURLWithPath: path)))
        let session = CarSession(baseURL: plan.worker, accessToken: plan.token, deviceId: nil, linkKey: "me")
        for item in plan.uploads {
            let upload = try OutgoingUpload(
                uploadId: item.uploadId, baseURL: plan.worker, linkKey: "me", name: item.name, size: item.size,
                partBytes: item.partBytes, directS3: item.directS3, sealing: item.sealing)
            let outbox = UploadOutbox(directory: directory)
            try FileManager.default.copyItem(at: URL(fileURLWithPath: item.path), to: outbox.incoming(upload))
            try outbox.add(upload)
        }
        // The app is closed after every part, so every run starts from what the disk remembers.
        var runs = 0
        while true {
            runs += 1
            XCTAssertLessThan(runs, 200)
            let parts = Counter()
            let outcome = await UploadEngine(outbox: UploadOutbox(directory: directory), session: { session })
                .run(shouldStop: { parts.value > 0 }, onChange: { _ in parts.add() })
            if outcome == .idle { break }
        }
        let left = UploadOutbox(directory: directory).list()
        XCTAssertEqual(left.map(\.refusal), left.map { _ in nil })
        XCTAssertTrue(left.allSatisfy(\.finished) && left.count == plan.uploads.count)
        XCTAssertGreaterThan(runs, plan.uploads.count, "no upload took more than one part")
        print("[uploads] \(runs) runs")
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.sync { count } }
    func add() { lock.sync { count += 1 } }
}
