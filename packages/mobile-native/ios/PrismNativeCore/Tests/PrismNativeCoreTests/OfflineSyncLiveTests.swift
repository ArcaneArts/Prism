import Foundation
@testable import PrismNativeCore
import XCTest

/// Background sync against a real temp worker and Docker MinIO. `tests/e2e/run_phase5_web_e2e.py`
/// (section `offline_sync`) sets it up and runs it; without its environment the test is skipped.
///
///   PRISM_LIVE_WORKER_URL, PRISM_LIVE_ACCESS_TOKEN  a companion session on the temp worker
///   PRISM_LIVE_DEVICE_ID                            the offline device with the rules
///   PRISM_LIVE_DIR                                  where the vault, manifest and partials live
///   PRISM_LIVE_EXPECT                               "signedOut", "download", "repair" or "removed"
///   PRISM_LIVE_RESULT                               a JSON file the E2E reads back
final class OfflineSyncLiveTests: XCTestCase {
    func testSyncsAgainstALiveWorker() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["PRISM_LIVE_WORKER_URL"].flatMap(URL.init(string:)), let token = env["PRISM_LIVE_ACCESS_TOKEN"],
              let deviceId = env["PRISM_LIVE_DEVICE_ID"], let dir = env["PRISM_LIVE_DIR"].map(URL.init(fileURLWithPath:)),
              let expect = env["PRISM_LIVE_EXPECT"], let resultPath = env["PRISM_LIVE_RESULT"]
        else { throw XCTSkip("run by tests/e2e/run_phase5_web_e2e.py (offline_sync)") }

        let session = CarSession(baseURL: base, accessToken: token, deviceId: deviceId)
        let vault = OfflineVault(directory: dir.appendingPathComponent("vault"))
        let manifest = OfflineManifest(url: dir.appendingPathComponent("sync/manifest.json"))
        let partials = dir.appendingPathComponent("sync/partial")
        // Small slices so the cut-off lands mid-file.
        let engine = OfflineSyncEngine(session: {
            if expect == "signedOut", let files = try? FileManager.default.contentsOfDirectory(at: partials, includingPropertiesForKeys: [.fileSizeKey]),
               try files.contains(where: { try $0.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0 > 0 }) { return nil }
            return session
        }, vault: vault, manifest: manifest, partialDir: partials, sliceBytes: 64 * 1024)

        var result: [String: Any] = [:]
        if expect == "download" {
            var checks = 0
            let cut = try await engine.run(deviceId: deviceId, stopReason: {
                checks += 1
                return checks > 4 ? "stopped" : nil
            })
            XCTAssertEqual(cut.stoppedReason, "stopped")
            let partialBytes = ((try? FileManager.default.contentsOfDirectory(at: partials, includingPropertiesForKeys: [.fileSizeKey])) ?? [])
                .reduce(0) { $0 + ((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }
            XCTAssertGreaterThan(partialBytes, 0, "the cut-off run left no partial download")
            result["partialBytes"] = partialBytes
            result["cutDownloaded"] = cut.downloaded
        }
        let report = try await engine.run(deviceId: deviceId)
        if expect == "signedOut" {
            XCTAssertEqual(report.stoppedReason, "session changed")
            XCTAssertTrue(report.downloaded.isEmpty && manifest.list().isEmpty)
            XCTAssertEqual(report.heldFiles, 0)
        } else {
            XCTAssertNil(report.stoppedReason)
        }
        XCTAssertFalse(report.retry, "\(report.failed)")
        XCTAssertEqual(report.failed, [])
        result["downloaded"] = report.downloaded
        result["removed"] = report.removed
        result["heldFiles"] = report.heldFiles
        result["heldBytes"] = report.heldBytes
        result["vault"] = manifest.list().map { ["mediaFileId": $0.mediaFileId, "path": vault.fileURL(forSourceObjectId: $0.sourceObjectId).path] }
        try JSONSerialization.data(withJSONObject: result).write(to: URL(fileURLWithPath: resultPath))
    }
}
