import Foundation
@testable import PrismNativeCore
import XCTest

/// A stand-in worker and S3 for background sync: the offline plan, download requests that return
/// encrypted S3 URLs, ranged ciphertext that can be cut off mid-file, and holdings reports.
final class OfflineStubProtocol: URLProtocol {
    struct File { let mediaFileId: String; let objectId: String; let plain: [UInt8]; let cipher: [UInt8]; let params: [String: Any] }

    nonisolated(unsafe) static var plan: [String] = []
    nonisolated(unsafe) static var files: [String: File] = [:]
    nonisolated(unsafe) static var reports: [[[String: Any]]] = []
    nonisolated(unsafe) static var ranges: [String] = []
    nonisolated(unsafe) static var workerRequests: [URLRequest] = []
    nonisolated(unsafe) static var onWorkerRequest: ((String) -> Void)?
    /// Ranged requests left before storage starts failing with 503 (nil: never).
    nonisolated(unsafe) static var rangesBeforeOutage: Int?
    nonisolated(unsafe) static var planStatus = 200
    nonisolated(unsafe) static var planOverride: [String: Any]?
    nonisolated(unsafe) static var allowDownload = true
    static let lock = NSLock()

    static func reset() {
        lock.withLock {
            plan = []; files = [:]; reports = []; ranges = []; rangesBeforeOutage = nil; planStatus = 200
            allowDownload = true
            planOverride = nil
            workerRequests = []
            onWorkerRequest = nil
        }
    }

    static func add(_ mediaFileId: String, bytes: Int, unencrypted: Bool = false) throws {
        let key = try PrismCryptFileKey(key: (0 ..< 32).map { UInt8($0) }, salt: (0 ..< 32).map { UInt8($0 + 7) }, chunkSize: 4096)
        let plain = (0 ..< bytes).map { UInt8(($0 * 13 + mediaFileId.count) % 251) }
        let cipher = try PrismCrypt.encryptAll(fileKey: key, plaintext: plain)
        let objectId = "obj-\(mediaFileId)"
        var params: [String: Any] = [
            "source_object_id": objectId,
            "file_key_b64": Data((0 ..< 32).map { UInt8($0) }).base64EncodedString(),
            "file_salt_b64": Data((0 ..< 32).map { UInt8($0 + 7) }).base64EncodedString(),
            "chunk_size_bytes": 4096,
            "ciphertext_size_bytes": cipher.count,
            "plaintext_size_bytes": plain.count,
            "cipher_suite": "aes256_gcm_v1",
        ]
        if unencrypted { params = [:] }
        lock.withLock { files[mediaFileId] = File(mediaFileId: mediaFileId, objectId: objectId, plain: plain, cipher: cipher, params: params) }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    private func body() -> [String: Any] {
        var data = request.httpBody ?? Data()
        if data.isEmpty, let stream = request.httpBodyStream {
            stream.open()
            var buf = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let n = stream.read(&buf, maxLength: buf.count)
                if n <= 0 { break }
                data.append(buf, count: n)
            }
            stream.close()
        }
        return ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any]) ?? [:]
    }

    override func startLoading() {
        let url = request.url!
        let path = url.path
        let method = request.httpMethod ?? "GET"
        let auth = request.value(forHTTPHeaderField: "Authorization")
        let range = request.value(forHTTPHeaderField: "Range")
        let json = body()
        let (code, headers, payload): (Int, [String: String], Data) = Self.lock.withLock {
            func reply(_ code: Int, _ obj: [String: Any]) -> (Int, [String: String], Data) {
                (code, ["Content-Type": "application/json"], try! JSONSerialization.data(withJSONObject: obj))
            }
            if url.host == "s3.test" {
                let id = String(path.dropFirst())
                guard let file = Self.files.values.first(where: { $0.objectId == id }) else { return (404, [:], Data()) }
                guard let range, range.hasPrefix("bytes=") else { return (200, [:], Data(file.cipher)) }
                Self.ranges.append(range)
                if let left = Self.rangesBeforeOutage {
                    if left <= 0 { return (503, [:], Data()) }
                    Self.rangesBeforeOutage = left - 1
                }
                let parts = range.dropFirst(6).split(separator: "-").compactMap { Int($0) }
                let start = parts[0], end = min(parts.count > 1 ? parts[1] : file.cipher.count - 1, file.cipher.count - 1)
                return (206, ["Content-Range": "bytes \(start)-\(end)/\(file.cipher.count)"], Data(file.cipher[start ... end]))
            }
            Self.workerRequests.append(request)
            Self.onWorkerRequest?(url.lastPathComponent)
            guard auth == "Bearer bg" || auth == "Bearer renewed" else { return reply(401, ["message": "invalid token"]) }
            if method == "GET", path == "/api/v1/offline/plan" {
                if Self.planStatus != 200 { return reply(Self.planStatus, ["message": "down"]) }
                if let override = Self.planOverride { return reply(200, override) }
                let files = Self.plan.compactMap { id -> [String: Any]? in
                    guard let f = Self.files[id] else { return nil }
                    return ["media_file_id": id, "item_id": "item-\(id)", "title": "Title \(id)", "size_bytes": f.plain.count]
                }
                let total = files.reduce(0) { $0 + ($1["size_bytes"] as! Int) }
                return reply(200, ["device_id": "dev-1", "total_bytes": total, "files": files])
            }
            if method == "POST", path == "/api/v1/offline/devices/dev-1/download" {
                guard Self.allowDownload else { return reply(403, ["message": "Download revoked"]) }
                guard let id = json["media_file_id"] as? String, let f = Self.files[id], json.count == 2,
                      json["item_id"] as? String == "item-\(id)" else { return reply(404, ["message": "no such file"]) }
                if f.params.isEmpty {
                    return reply(400, ["message": "This file isn't on encrypted S3"])
                }
                return reply(200, ["delivery": "s3_direct", "stream_url": "https://s3.test/\(f.objectId)", "decryption": f.params])
            }
            if method == "POST", path.hasSuffix("/report"), path.hasPrefix("/api/v1/offline/devices/dev-1") {
                Self.reports.append(json["files"] as? [[String: Any]] ?? [])
                return reply(200, ["ok": true])
            }
            XCTFail("unexpected \(method) \(path)")
            return reply(404, ["message": "unexpected \(method) \(path)"])
        }
        let response = HTTPURLResponse(url: url, statusCode: code, httpVersion: "HTTP/1.1", headerFields: headers)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: payload)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private final class SyncAccount: @unchecked Sendable {
    private let lock = NSLock()
    private var value: CarSession?

    var current: CarSession? {
        get { lock.withLock { value } }
        set { lock.withLock { value = newValue } }
    }
}

final class OfflineSyncTests: XCTestCase {
    var dir: URL!
    var urlSession: URLSession!
    private let account = SyncAccount()
    let session = CarSession(baseURL: URL(string: "https://worker.test")!, accessToken: "bg", deviceId: "car-companion", linkKey: "primary")

    override func setUp() {
        OfflineStubProtocol.reset()
        account.current = session
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("prism-test-offline-\(UUID().uuidString)")
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [OfflineStubProtocol.self]
        urlSession = URLSession(configuration: config)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: dir)
    }

    var vault: OfflineVault { OfflineVault(directory: dir.appendingPathComponent("vault")) }
    var manifest: OfflineManifest { OfflineManifest(url: dir.appendingPathComponent("sync/manifest.json")) }
    var partials: URL { dir.appendingPathComponent("sync/partial") }

    func engine(signedIn: Bool = true, free: Int64 = .max, slice: Int64 = 4096) -> OfflineSyncEngine {
        return OfflineSyncEngine(
            session: { [account] in signedIn ? account.current : nil }, vault: vault, manifest: manifest, partialDir: partials,
            urlSession: urlSession, freeBytes: { free }, sliceBytes: slice)
    }

    func vaultBytes(_ id: String) -> [UInt8]? {
        (try? Data(contentsOf: vault.fileURL(forSourceObjectId: "obj-\(id)"))).map { [UInt8]($0) }
    }

    func testSwitchingProfilesDoesNotForwardThePlanOrReport() async throws {
        try OfflineStubProtocol.add("m1", bytes: 10_000)
        OfflineStubProtocol.plan = ["m1"]
        let report = try await engine().run(deviceId: "dev-1", onProgress: { [self] _, _, _ in
            account.current = CarSession(baseURL: session.baseURL, accessToken: "renewed", deviceId: session.deviceId, linkKey: "kids")
        })
        XCTAssertEqual(OfflineStubProtocol.workerRequests.map(\.httpMethod), ["GET"])
        XCTAssertEqual(report.stoppedReason, "session changed")
        XCTAssertTrue(report.failed.isEmpty && report.downloaded.isEmpty)
        XCTAssertTrue(OfflineStubProtocol.ranges.isEmpty)
    }

    func testSignOutDuringTransferDoesNotPublishTheFileOrReport() async throws {
        try OfflineStubProtocol.add("m1", bytes: 10_000)
        OfflineStubProtocol.plan = ["m1"]
        let report = try await engine().run(deviceId: "dev-1", stopReason: { [account] in
            if !OfflineStubProtocol.ranges.isEmpty { account.current = nil }
            return nil
        })
        XCTAssertEqual(report.stoppedReason, "session changed")
        XCTAssertEqual(OfflineStubProtocol.ranges.count, 1)
        XCTAssertTrue(OfflineStubProtocol.reports.isEmpty && manifest.list().isEmpty)
        XCTAssertNil(vaultBytes("m1"))
    }

    func testRefreshKeepsThePlanAndReportsWithTheNewToken() async throws {
        try OfflineStubProtocol.add("m1", bytes: 10_000)
        OfflineStubProtocol.plan = ["m1"]
        let report = try await engine().run(deviceId: "dev-1", onProgress: { [self] _, _, _ in
            account.current = CarSession(baseURL: session.baseURL, accessToken: "renewed", deviceId: session.deviceId, linkKey: session.linkKey)
        })
        XCTAssertEqual(report.downloaded, ["m1"])
        XCTAssertEqual(OfflineStubProtocol.workerRequests.map { $0.value(forHTTPHeaderField: "Authorization") },
                       ["Bearer bg", "Bearer renewed", "Bearer renewed"])
    }

    func testLatePlanCannotClearAnotherSessionsVault() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1"]
        _ = try await engine().run(deviceId: "dev-1")
        OfflineStubProtocol.plan = []
        OfflineStubProtocol.onWorkerRequest = { [account, session] action in
            if action == "plan" {
                account.current = CarSession(baseURL: session.baseURL, accessToken: "renewed", deviceId: "new-device", linkKey: session.linkKey)
            }
        }
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.stoppedReason, "session changed")
        XCTAssertTrue(report.removed.isEmpty && !report.retry)
        XCTAssertEqual(report.heldFiles, 0)
        XCTAssertEqual(report.heldBytes, 0)
        XCTAssertEqual(OfflineStubProtocol.reports.count, 1)
        XCTAssertEqual(manifest.list().map(\.mediaFileId), ["m1"])
        XCTAssertEqual(vaultBytes("m1"), OfflineStubProtocol.files["m1"]?.plain)
    }

    func testWorkerChangeDuringAuthorizationNeverReachesStorage() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1"]
        OfflineStubProtocol.onWorkerRequest = { [account, session] action in
            if action == "download" {
                account.current = CarSession(baseURL: URL(string: "https://new.test")!, accessToken: "renewed", deviceId: session.deviceId, linkKey: session.linkKey)
            }
        }
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.stoppedReason, "session changed")
        XCTAssertEqual(OfflineStubProtocol.workerRequests.count, 2)
        XCTAssertTrue(OfflineStubProtocol.ranges.isEmpty && manifest.list().isEmpty)
    }

    func testUnlinkedTokenChangeWhileReportingHidesTheResult() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1"]
        account.current = CarSession(baseURL: session.baseURL, accessToken: "bg", deviceId: nil)
        OfflineStubProtocol.onWorkerRequest = { [account, session] action in
            if action == "report" {
                account.current = CarSession(baseURL: session.baseURL, accessToken: "renewed", deviceId: nil)
            }
        }
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.stoppedReason, "session changed")
        XCTAssertEqual(OfflineStubProtocol.reports.count, 1)
        XCTAssertTrue(report.downloaded.isEmpty && report.heldFiles == 0 && !report.retry)
    }

    func testDownloadsThePlanInOrderAndReportsHoldings() async throws {
        try OfflineStubProtocol.add("m1", bytes: 10_000)
        try OfflineStubProtocol.add("m2", bytes: 5_000)
        OfflineStubProtocol.plan = ["m2", "m1"]
        var progress: [String] = []
        let report = try await engine().run(deviceId: "dev-1", onProgress: { title, i, n in progress.append("\(title) \(i)/\(n)") })
        XCTAssertEqual(report.downloaded, ["m2", "m1"])
        XCTAssertEqual(progress, ["Title m2 0/2", "Title m1 1/2"])
        XCTAssertEqual(report.heldFiles, 2)
        XCTAssertEqual(report.heldBytes, 15_000)
        XCTAssertNil(report.stoppedReason)
        XCTAssertFalse(report.retry)
        XCTAssertEqual(vaultBytes("m1"), OfflineStubProtocol.files["m1"]!.plain)
        XCTAssertEqual(vaultBytes("m2"), OfflineStubProtocol.files["m2"]!.plain)
        let sent = OfflineStubProtocol.reports.last!.map { $0["media_file_id"] as! String }
        XCTAssertEqual(Set(sent), ["m1", "m2"])
        XCTAssertTrue((try? FileManager.default.contentsOfDirectory(atPath: partials.path))?.isEmpty ?? true)

        // A second run has nothing to do but still reports.
        let again = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(again.downloaded, [])
        XCTAssertEqual(OfflineStubProtocol.reports.count, 2)
    }

    func testRemovesWhatThePlanDropped() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        try OfflineStubProtocol.add("m2", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1", "m2"]
        _ = try await engine().run(deviceId: "dev-1")
        OfflineStubProtocol.plan = ["m2"]
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.removed, ["m1"])
        XCTAssertNil(vaultBytes("m1"))
        XCTAssertNotNil(vaultBytes("m2"))
        XCTAssertEqual(manifest.list().map(\.mediaFileId), ["m2"])
        XCTAssertEqual(OfflineStubProtocol.reports.last!.map { $0["media_file_id"] as! String }, ["m2"])
    }

    func testRepairsOnlyMissingOrTruncatedCopiesAndReportsFailedRepairsAsAbsent() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        try OfflineStubProtocol.add("m2", bytes: 4_000)
        OfflineStubProtocol.plan = ["m1", "m2"]
        _ = try await engine().run(deviceId: "dev-1")
        try vault.remove(sourceObjectId: "obj-m1")
        let repaired = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(repaired.downloaded, ["m1"])
        XCTAssertEqual(vaultBytes("m1"), OfflineStubProtocol.files["m1"]?.plain)
        try Data([42]).write(to: vault.fileURL(forSourceObjectId: "obj-m2"))
        OfflineStubProtocol.allowDownload = false
        let denied = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(denied.failed.map(\.error), ["Download revoked"])
        XCTAssertEqual(denied.heldFiles, 1)
        XCTAssertEqual(denied.heldBytes, 3_000)
        XCTAssertEqual(OfflineStubProtocol.reports.last?.compactMap { $0["media_file_id"] as? String }, ["m1"])
        OfflineStubProtocol.allowDownload = true
        let retry = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(retry.downloaded, ["m2"])
        XCTAssertEqual(vaultBytes("m2"), OfflineStubProtocol.files["m2"]?.plain)
    }

    func testAChangedSizeInThePlanReplacesAnIntactCopy() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1"]
        _ = try await engine().run(deviceId: "dev-1")
        try OfflineStubProtocol.add("m1", bytes: 4_000)
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.downloaded, ["m1"])
        XCTAssertEqual(report.heldBytes, 4_000)
        XCTAssertEqual(vaultBytes("m1"), OfflineStubProtocol.files["m1"]?.plain)
    }

    func testAnotherDevicesPlanOrAnIncompletePlanCannotClearTheVault() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1"]
        _ = try await engine().run(deviceId: "dev-1")
        let row: [String: Any] = ["media_file_id": "m2", "item_id": "item-m2", "title": "Title m2", "size_bytes": 3_000]
        let invalid: [[String: Any]] = [
            ["device_id": "dev-1", "total_bytes": 0],
            ["device_id": "dev-1", "total_bytes": 0, "files": [["media_file_id": "m2"]]],
            ["device_id": "other", "total_bytes": 0, "files": []],
            ["device_id": "dev-1", "total_bytes": 3_000, "files": []],
            ["device_id": "dev-1", "total_bytes": 6_000, "files": [row, row]],
        ]
        for response in invalid {
            OfflineStubProtocol.planOverride = response
            do {
                _ = try await engine().run(deviceId: "dev-1")
                XCTFail("Accepted an invalid plan")
            } catch is TransientSyncError {}
            XCTAssertEqual(OfflineStubProtocol.reports.count, 1)
            XCTAssertEqual(manifest.list().map(\.mediaFileId), ["m1"])
            XCTAssertEqual(vaultBytes("m1")?.count, 3_000)
        }
    }

    func testDroppingOneReferenceKeepsTheSharedVaultCopy() async throws {
        try OfflineStubProtocol.add("m1", bytes: 3_000)
        OfflineStubProtocol.plan = ["m1"]
        _ = try await engine().run(deviceId: "dev-1")
        try manifest.put(OfflineManifestEntry(mediaFileId: "another-library", sourceObjectId: "obj-m1", bytes: 3_000))
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.removed, ["another-library"])
        XCTAssertTrue(report.downloaded.isEmpty)
        XCTAssertEqual(vaultBytes("m1"), OfflineStubProtocol.files["m1"]?.plain)
    }

    func testARevokedDownloadNeverFallsBackToPlayback() async throws {
        try OfflineStubProtocol.add("m1", bytes: 20_000)
        OfflineStubProtocol.plan = ["m1"]
        OfflineStubProtocol.allowDownload = false
        let report = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(report.failed.map(\.error), ["Download revoked"])
        XCTAssertFalse(report.retry)
        XCTAssertTrue(OfflineStubProtocol.ranges.isEmpty)
        XCTAssertTrue(manifest.list().isEmpty)
        XCTAssertEqual(OfflineStubProtocol.reports.map(\.count), [0])
    }

    func testAStorageOutageKeepsThePartialAndTheNextRunResumesIt() async throws {
        try OfflineStubProtocol.add("m1", bytes: 20_000)
        OfflineStubProtocol.plan = ["m1"]
        OfflineStubProtocol.rangesBeforeOutage = 2
        let cut = try await engine().run(deviceId: "dev-1")
        XCTAssertTrue(cut.retry)
        XCTAssertEqual(cut.failed.map(\.mediaFileId), ["m1"])
        XCTAssertEqual(cut.heldFiles, 0)
        let part = partials.appendingPathComponent("obj-m1.bin.enc.part")
        XCTAssertEqual((try FileManager.default.attributesOfItem(atPath: part.path)[.size] as? NSNumber)?.intValue, 8192)

        OfflineStubProtocol.rangesBeforeOutage = nil
        OfflineStubProtocol.ranges = []
        let resumed = try await engine().run(deviceId: "dev-1")
        XCTAssertEqual(resumed.downloaded, ["m1"])
        XCTAssertEqual(OfflineStubProtocol.ranges.first, "bytes=8192-12287")
        XCTAssertEqual(vaultBytes("m1"), OfflineStubProtocol.files["m1"]!.plain)
        XCTAssertFalse(FileManager.default.fileExists(atPath: part.path))
    }

    func testStopsBetweenSlicesAndStillReports() async throws {
        try OfflineStubProtocol.add("m1", bytes: 20_000)
        OfflineStubProtocol.plan = ["m1"]
        var asked = 0
        let report = try await engine().run(deviceId: "dev-1", stopReason: {
            asked += 1
            return asked > 3 ? "waiting for Wi-Fi" : nil
        })
        XCTAssertEqual(report.stoppedReason, "waiting for Wi-Fi")
        XCTAssertEqual(report.downloaded, [])
        XCTAssertEqual(OfflineStubProtocol.reports.count, 1)
        XCTAssertEqual(OfflineStubProtocol.ranges.count, 1)
    }

    func testRefusesWhenThereIsNoRoomAndSkipsFilesNotOnEncryptedS3() async throws {
        try OfflineStubProtocol.add("big", bytes: 50_000)
        try OfflineStubProtocol.add("local", bytes: 1_000, unencrypted: true)
        OfflineStubProtocol.plan = ["big", "local"]
        let report = try await engine(free: 10_000).run(deviceId: "dev-1")
        XCTAssertEqual(report.downloaded, [])
        XCTAssertFalse(report.retry)
        XCTAssertEqual(report.failed.map(\.mediaFileId), ["big", "local"])
        XCTAssertTrue(report.failed[0].error.contains("Not enough space"), report.failed[0].error)
        XCTAssertTrue(report.failed[1].error.contains("isn't on encrypted S3"), report.failed[1].error)
        XCTAssertTrue(OfflineStubProtocol.ranges.isEmpty)
    }

    func testAnUnreachablePlanThrowsTransientAndNoSessionMeansNotSignedIn() async throws {
        OfflineStubProtocol.planStatus = 503
        do {
            _ = try await engine().run(deviceId: "dev-1")
            XCTFail("expected a transient error")
        } catch let e as TransientSyncError {
            XCTAssertTrue(e.message.contains("503"))
        }
        let out = try await engine(signedIn: false).run(deviceId: "dev-1")
        XCTAssertEqual(out.stoppedReason, "not signed in")
        XCTAssertTrue(OfflineStubProtocol.reports.isEmpty)
    }

    func testManifestAdoptsOnlyFilesTheVaultHas() throws {
        let m = manifest
        try m.put(OfflineManifestEntry(mediaFileId: "a", sourceObjectId: "oa", bytes: 1))
        try m.adopt(
            [OfflineManifestEntry(mediaFileId: "a", sourceObjectId: "other", bytes: 9),
             OfflineManifestEntry(mediaFileId: "b", sourceObjectId: "ob", bytes: 2),
             OfflineManifestEntry(mediaFileId: "c", sourceObjectId: "oc", bytes: 3)],
            present: { $0.sourceObjectId != "oc" })
        XCTAssertEqual(m.list().map(\.mediaFileId), ["a", "b"])
        XCTAssertEqual(m.list().first?.sourceObjectId, "oa")
    }

    func testScheduleFollowsTheSettingsAndBacksOff() {
        let now = Date(timeIntervalSince1970: 1_000)
        XCTAssertNil(OfflineSyncSchedule.next(OfflineSyncSettings(enabled: false, deviceId: "d"), now: now, failedRuns: 0))
        let normal = OfflineSyncSchedule.next(OfflineSyncSettings(enabled: true, deviceId: "d", chargingOnly: true), now: now, failedRuns: 0)!
        XCTAssertTrue(normal.requiresExternalPower)
        XCTAssertEqual(normal.earliestBegin.timeIntervalSince(now), 6 * 3600)
        let settings = OfflineSyncSettings(enabled: true, deviceId: "d")
        XCTAssertEqual(OfflineSyncSchedule.next(settings, now: now, failedRuns: 1)!.earliestBegin.timeIntervalSince(now), 60)
        XCTAssertEqual(OfflineSyncSchedule.next(settings, now: now, failedRuns: 3)!.earliestBegin.timeIntervalSince(now), 240)
        XCTAssertEqual(OfflineSyncSchedule.next(settings, now: now, failedRuns: 40)!.earliestBegin.timeIntervalSince(now), 6 * 3600)
        XCTAssertFalse(OfflineSyncSchedule.next(settings, now: now, failedRuns: 0)!.requiresExternalPower)
        let decoded = try? JSONDecoder().decode(OfflineSyncSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(decoded, settings)
    }
}
