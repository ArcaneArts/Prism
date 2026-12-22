import Foundation

extension URLSession {
    /// iOS 14-compatible async wrapper over `dataTask` (the built-in `data(for:)` is iOS 15+).
    func prismData(for request: URLRequest) async throws -> (Data, URLResponse) {
        let box = TaskBox()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                let task = dataTask(with: request) { data, response, error in
                    if let error {
                        cont.resume(throwing: error)
                    } else if let response {
                        cont.resume(returning: (data ?? Data(), response))
                    } else {
                        cont.resume(throwing: URLError(.badServerResponse))
                    }
                }
                box.start(task)
            }
        } onCancel: {
            box.cancel()
        }
    }

    /// iOS 14-compatible async wrapper over `downloadTask`. The temporary file is moved to a
    /// caller-owned location before the completion handler returns (the system deletes the original).
    func prismDownload(for request: URLRequest) async throws -> (URL, URLResponse) {
        let box = TaskBox()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                let task = downloadTask(with: request) { location, response, error in
                    if let error {
                        cont.resume(throwing: error)
                        return
                    }
                    guard let location, let response else {
                        cont.resume(throwing: URLError(.badServerResponse))
                        return
                    }
                    let owned = FileManager.default.temporaryDirectory
                        .appendingPathComponent("prism-dl-\(UUID().uuidString).enc")
                    do {
                        try FileManager.default.moveItem(at: location, to: owned)
                        cont.resume(returning: (owned, response))
                    } catch {
                        cont.resume(throwing: error)
                    }
                }
                box.start(task)
            }
        } onCancel: {
            box.cancel()
        }
    }
}

final class TaskBox: @unchecked Sendable {
    private let lock = NSLock()
    private var task: URLSessionTask?

    func start(_ task: URLSessionTask) {
        lock.sync { self.task = task }
        if Task.isCancelled { task.cancel() } else { task.resume() }
    }

    func cancel() {
        lock.sync { task }?.cancel()
    }
}
