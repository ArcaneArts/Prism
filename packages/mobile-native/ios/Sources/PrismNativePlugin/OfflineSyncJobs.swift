import BackgroundTasks
import Foundation
import Network

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// Background offline sync on iOS: a BGProcessingTask that runs `OfflineSyncEngine` with the
/// companion session (the one CarPlay uses), so the vault follows the worker's plan with the app
/// closed. The system decides when it runs; it asks for network and, if the user chose it, power.
/// "Wi-Fi only" is checked against the live path, because BGTaskScheduler can't wait for Wi-Fi.
public enum PrismOfflineSync {
    public static let taskIdentifier = "art.arcane.prism.offline-sync"

    private static let defaults = UserDefaults(suiteName: "art.arcane.prism.offline-sync") ?? .standard
    private static let queue = OfflineSyncQueue()
    nonisolated(unsafe) private static var registered = false

    /// Call from `application(_:didFinishLaunchingWithOptions:)`, before it returns.
    public static func register() {
        guard !registered else { return }
        registered = true
        BGTaskScheduler.shared.register(forTaskWithIdentifier: taskIdentifier, using: nil) { task in
            guard let task = task as? BGProcessingTask else { return task.setTaskCompleted(success: false) }
            handle(task)
        }
        schedule()
    }

    // MARK: - State

    static var supportDirectory: URL {
        let base = (try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true))
            ?? FileManager.default.temporaryDirectory
        return base.appendingPathComponent("PrismOfflineSync", isDirectory: true)
    }

    static func vault() -> OfflineVault {
        OfflineVault(directory: (try? OfflineVault.defaultDirectory())
            ?? FileManager.default.temporaryDirectory.appendingPathComponent("PrismOfflineVault"))
    }

    static func manifest() -> OfflineManifest {
        OfflineManifest(url: supportDirectory.appendingPathComponent("manifest.json"))
    }

    static var settings: OfflineSyncSettings? {
        defaults.data(forKey: "settings").flatMap { try? JSONDecoder().decode(OfflineSyncSettings.self, from: $0) }
    }

    static var lastResult: [String: Any]? {
        defaults.data(forKey: "last").flatMap { (try? JSONSerialization.jsonObject(with: $0)) as? [String: Any] }
    }

    /// Why the last schedule request failed (the Simulator and Low Power Mode refuse some), or nil.
    static var scheduleError: String? { defaults.string(forKey: "scheduleError") }

    private static var failedRuns: Int {
        get { defaults.integer(forKey: "failedRuns") }
        set { defaults.set(newValue, forKey: "failedRuns") }
    }

    /// Saves the settings and asks for (or cancels) the next background run.
    static func configure(_ settings: OfflineSyncSettings, handed: [OfflineManifestEntry]) async throws {
        try await queue.enqueue {
            try manifest().adopt(handed, present: vault().contains)
            defaults.set(try JSONEncoder().encode(settings), forKey: "settings")
            failedRuns = 0
            schedule()
        }
    }

    static func schedule() {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: taskIdentifier)
        guard let settings, let next = OfflineSyncSchedule.next(settings, now: Date(), failedRuns: failedRuns) else {
            defaults.removeObject(forKey: "scheduleError")
            return
        }
        let request = BGProcessingTaskRequest(identifier: taskIdentifier)
        request.requiresNetworkConnectivity = true
        request.requiresExternalPower = next.requiresExternalPower
        request.earliestBeginDate = next.earliestBegin
        do {
            try BGTaskScheduler.shared.submit(request)
            defaults.removeObject(forKey: "scheduleError")
        } catch {
            defaults.set("\(error)", forKey: "scheduleError")
        }
    }

    /// Logout: drop the manifest, half-finished downloads and the last result.
    static func forget() async throws -> Int {
        try await queue.enqueue {
            defaults.removeObject(forKey: "settings")
            defaults.removeObject(forKey: "last")
            failedRuns = 0
            schedule()
            let removed = try vault().wipe()
            do { try FileManager.default.removeItem(at: supportDirectory) }
            catch CocoaError.fileNoSuchFile {}
            return removed
        }
    }

    // MARK: - Runs

    /// One sync at a time (a background run and "Sync now" share the vault). Nil when sync was
    /// never configured on this device.
    static func run(
        stopReason: @escaping @Sendable () -> String? = { nil },
        onProgress: @escaping @Sendable (String, Int, Int) -> Void = { _, _, _ in }
    ) async throws -> OfflineSyncReport? {
        return try await queue.enqueue {
            guard let settings else { return nil }
            let engine = OfflineSyncEngine(
                session: { try await CarAccount.auth.session() },
                vault: vault(), manifest: manifest(),
                partialDir: supportDirectory.appendingPathComponent("partial", isDirectory: true))
            let report = try await engine.run(deviceId: settings.deviceId, stopReason: stopReason, onProgress: onProgress)
            if report.stoppedReason == OfflineSyncReport.sessionChanged {
                defaults.removeObject(forKey: "last")
                return report
            }
            if var json = (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(report))) as? [String: Any] {
                json["finishedAt"] = Int64(Date().timeIntervalSince1970 * 1000)
                if let data = try? JSONSerialization.data(withJSONObject: json) { defaults.set(data, forKey: "last") }
            }
            return report
        }
    }

    private static func handle(_ task: BGProcessingTask) {
        let expired = ExpiryFlag()
        task.expirationHandler = { expired.set() }
        Task {
            let network = await NetworkWatch.start()
            let wifiOnly = settings?.wifiOnly ?? true
            var succeeded = false
            do {
                let report = try await run(stopReason: {
                    if expired.isSet { return "stopped" }
                    if wifiOnly, !network.unmetered { return "waiting for Wi-Fi" }
                    return nil
                })
                // "waiting for Wi-Fi" isn't a failure: try again at the normal interval.
                succeeded = report.map { !$0.retry && $0.stoppedReason != "stopped" } ?? true
            } catch {
                succeeded = false
            }
            network.stop()
            failedRuns = succeeded ? 0 : failedRuns + 1
            schedule()
            task.setTaskCompleted(success: succeeded)
        }
    }

    static func status() -> [String: Any] {
        let s = settings
        var out: [String: Any] = [
            "enabled": s?.enabled ?? false,
            "wifiOnly": s?.wifiOnly ?? true,
            "chargingOnly": s?.chargingOnly ?? false,
            "deviceId": s?.deviceId ?? NSNull(),
            "held": manifest().list().filter(vault().contains).map { ["mediaFileId": $0.mediaFileId, "sourceObjectId": $0.sourceObjectId, "bytes": $0.bytes] },
            "last": lastResult ?? NSNull(),
        ]
        if let scheduleError { out["scheduleError"] = scheduleError }
        return out
    }
}

/// Runs one operation at a time, in the order asked.
private actor OfflineSyncQueue {
    private var tail: Task<Void, Never>?

    func enqueue<T: Sendable>(_ op: @escaping @Sendable () async throws -> T) async throws -> T {
        let previous = tail
        let task = Task {
            await previous?.value
            return try await op()
        }
        tail = Task { _ = try? await task.value }
        return try await task.value
    }
}

private final class ExpiryFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false
    var isSet: Bool { lock.withLock { value } }
    func set() { lock.withLock { value = true } }
}

/// The live network path. `unmetered` is Android's UNMETERED: up and not expensive (cellular or a
/// personal hotspot are expensive).
private final class NetworkWatch: @unchecked Sendable {
    private let monitor = NWPathMonitor()
    private let lock = NSLock()
    private var path: NWPath?

    var unmetered: Bool {
        lock.withLock { path.map { $0.status == .satisfied && !$0.isExpensive } ?? false }
    }

    /// Waits for the first path update (up to two seconds) so a run doesn't judge a blank path.
    static func start() async -> NetworkWatch {
        let watch = NetworkWatch()
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            let once = OnceFlag()
            watch.monitor.pathUpdateHandler = { [weak watch] path in
                watch?.lock.withLock { watch?.path = path }
                if once.take() { done.resume() }
            }
            watch.monitor.start(queue: DispatchQueue(label: "art.arcane.prism.offline-sync.network"))
            DispatchQueue.global().asyncAfter(deadline: .now() + 2) {
                if once.take() { done.resume() }
            }
        }
        return watch
    }

    func stop() { monitor.cancel() }
}

private final class OnceFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var taken = false
    func take() -> Bool { lock.withLock { defer { taken = true }; return !taken } }
}
