import BackgroundTasks
import Foundation
import Network
import UIKit

#if canImport(PrismNativeCore)
import PrismNativeCore
#endif

/// Sends the uploads the page handed over. At once while the app is open. After it leaves the screen,
/// iOS 26 lets an upload the user started run on and shows its progress. Older versions allow about
/// half a minute, then a background task goes on when the system starts it, or the app when it opens.
public enum PrismUploads {
    static let taskIdentifier = "art.arcane.prism.uploads"
    static let continuedIdentifier = "art.arcane.prism.uploads.continued"

    static let outbox: UploadOutbox = {
        let base = (try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true))
            ?? FileManager.default.temporaryDirectory
        return UploadOutbox(directory: base.appendingPathComponent("PrismUploads", isDirectory: true))
    }()

    private static let runner = UploadRunner(outbox: outbox)
    private static let network = NWPathMonitor()
    nonisolated(unsafe) private static var registered = false

    /// Call from `application(_:didFinishLaunchingWithOptions:)`, before it returns.
    @MainActor
    public static func register() {
        guard !registered else { return }
        registered = true
        outbox.sweep()
        BGTaskScheduler.shared.register(forTaskWithIdentifier: taskIdentifier, using: nil) { task in
            run(for: task)
        }
        if #available(iOS 26.0, *) {
            BGTaskScheduler.shared.register(forTaskWithIdentifier: continuedIdentifier, using: nil) { task in
                run(for: task)
            }
        }
        NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { leaveScreen() }
        }
        // Coming back and a new connection both cut a wait short.
        NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            wake()
        }
        network.pathUpdateHandler = { path in
            if path.status == .satisfied { wake() }
        }
        network.start(queue: DispatchQueue(label: "art.arcane.prism.uploads.network"))
    }

    /// Hears about every part, result and wait: the upload, and whether it waits for a connection.
    static func observe(_ listener: @escaping @Sendable (OutgoingUpload, Bool) -> Void) {
        Task { await runner.observe(listener) }
    }

    static func wake() {
        Task { await runner.wake() }
    }

    /// The user just started an upload, so iOS may keep the app running for it.
    static func start(_ upload: OutgoingUpload) {
        wake()
        if #available(iOS 26.0, *) {
            let request = BGContinuedProcessingTaskRequest(
                identifier: continuedIdentifier, title: "Uploading to Prism", subtitle: upload.name)
            // A second request while one runs is refused. The running one takes this file along.
            try? BGTaskScheduler.shared.submit(request)
        }
    }

    @MainActor
    private static func leaveScreen() {
        Task { @MainActor in
            guard await runner.hasWork() else { return }
            schedule()
            var grace = UIBackgroundTaskIdentifier.invalid
            @MainActor func end() {
                UIApplication.shared.endBackgroundTask(grace)
                grace = .invalid
            }
            grace = UIApplication.shared.beginBackgroundTask(withName: "Prism uploads") { MainActor.assumeIsolated { end() } }
            await runner.settle()
            if grace != .invalid { end() }
        }
    }

    private static func schedule() {
        let request = BGProcessingTaskRequest(identifier: taskIdentifier)
        request.requiresNetworkConnectivity = true
        try? BGTaskScheduler.shared.submit(request)
    }

    private static func run(for task: BGTask) {
        let work = Task {
            if #available(iOS 26.0, *), let shown = task as? BGContinuedProcessingTask {
                await runner.track(shown.progress)
            }
            await runner.wake()
            await runner.settle()
            let left = await runner.hasWork()
            if left { schedule() }
            task.setTaskCompleted(success: !left)
        }
        // The next part fails when the app is suspended. It is sent again then.
        task.expirationHandler = { work.cancel() }
    }
}

/// One engine at a time, started again after a wait while something is left.
private actor UploadRunner {
    typealias Listener = @Sendable (OutgoingUpload, Bool) -> Void

    private let outbox: UploadOutbox
    private let engine: UploadEngine
    private var listeners: [Listener] = []
    private var running: Task<Void, Never>?
    private var pause: Task<Void, Error>?
    private var woken = false
    private var progress: Progress?

    init(outbox: UploadOutbox) {
        self.outbox = outbox
        engine = UploadEngine(outbox: outbox, session: { try await CarAccount.auth.session() })
    }

    func observe(_ listener: @escaping Listener) { listeners.append(listener) }

    func track(_ progress: Progress) {
        self.progress = progress
        show()
    }

    func hasWork() -> Bool { outbox.list().contains { !$0.finished && $0.refusal == nil } }

    func wake() {
        woken = true
        pause?.cancel()
        guard running == nil else { return }
        running = Task {
            await loop()
            running = nil
        }
    }

    /// Returns once nothing is left, or as soon as the caller is cancelled: iOS ends an app that
    /// holds on to an expired task.
    func settle() async {
        while hasWork(), !Task.isCancelled { try? await Task.sleep(nanoseconds: 500_000_000) }
    }

    private func loop() async {
        var failures = 0
        while true {
            woken = false
            let outcome = await engine.run(onChange: { [weak self] upload in
                Task { await self?.tell(upload, waiting: false) }
            })
            if woken {
                failures = 0
                continue
            }
            if outcome == .idle { return }
            for upload in outbox.list() where !upload.finished && upload.refusal == nil { tell(upload, waiting: true) }
            failures += 1
            let seconds = min(60, 5 * (1 << min(failures - 1, 4)))
            pause = Task { try await Task.sleep(nanoseconds: UInt64(seconds) * 1_000_000_000) }
            _ = try? await pause?.value
        }
    }

    private func tell(_ upload: OutgoingUpload, waiting: Bool) {
        show()
        for listener in listeners { listener(upload, waiting) }
    }

    private func show() {
        guard let progress else { return }
        let uploads = outbox.list().filter { $0.refusal == nil }
        progress.totalUnitCount = Int64(uploads.reduce(0) { $0 + $1.total })
        progress.completedUnitCount = Int64(uploads.reduce(0) { $0 + ($1.finished ? $1.total : $1.sent) })
    }
}
