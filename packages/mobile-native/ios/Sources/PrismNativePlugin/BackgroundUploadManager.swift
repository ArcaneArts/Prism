import Foundation

/// Background `URLSession` uploads (Import All from the device) that continue while the app is
/// suspended. The app delegate forwards `handleEventsForBackgroundURLSession` via
/// `PrismNativePlugin.backgroundSessionCompletionHandler`.
final class BackgroundUploadManager: NSObject, URLSessionTaskDelegate, URLSessionDataDelegate {
    static let sessionIdentifier = "art.arcane.prism.background-uploads"
    static var backgroundSessionCompletionHandler: (() -> Void)?

    struct Status {
        var id: String
        var state: String
        var bytesSent: Int64
        var totalBytes: Int64
        var httpStatus: Int?
        var error: String?

        var json: [String: Any] {
            var out: [String: Any] = ["id": id, "state": state, "bytesSent": bytesSent, "totalBytes": totalBytes]
            out["httpStatus"] = httpStatus ?? NSNull()
            out["error"] = error ?? NSNull()
            return out
        }
    }

    private let lock = NSLock()
    private var statuses: [String: Status] = [:]
    private let onUpdate: (Status) -> Void
    private lazy var session: URLSession = {
        let config = URLSessionConfiguration.background(withIdentifier: Self.sessionIdentifier)
        config.sessionSendsLaunchEvents = true
        config.isDiscretionary = false
        return URLSession(configuration: config, delegate: self, delegateQueue: nil)
    }()

    init(onUpdate: @escaping (Status) -> Void) {
        self.onUpdate = onUpdate
        super.init()
    }

    func enqueue(url: URL, method: String, headers: [String: String], fileURL: URL) throws -> String {
        guard FileManager.default.isReadableFile(atPath: fileURL.path) else {
            throw NSError(domain: "PrismUpload", code: 1, userInfo: [NSLocalizedDescriptionKey: "file not readable: \(fileURL.path)"])
        }
        var request = URLRequest(url: url)
        request.httpMethod = method
        for (k, v) in headers { request.setValue(v, forHTTPHeaderField: k) }
        let size = (try? FileManager.default.attributesOfItem(atPath: fileURL.path)[.size] as? NSNumber)?.int64Value ?? 0
        let task = session.uploadTask(with: request, fromFile: fileURL)
        let id = UUID().uuidString
        task.taskDescription = id
        let status = Status(id: id, state: "queued", bytesSent: 0, totalBytes: size, httpStatus: nil, error: nil)
        lock.lock()
        statuses[id] = status
        lock.unlock()
        task.resume()
        onUpdate(status)
        return id
    }

    func status(_ id: String) -> Status? {
        lock.lock()
        defer { lock.unlock() }
        return statuses[id]
    }

    private func mutate(_ task: URLSessionTask, _ body: (inout Status) -> Void) {
        guard let id = task.taskDescription else { return }
        lock.lock()
        var s = statuses[id] ?? Status(id: id, state: "running", bytesSent: 0, totalBytes: 0, httpStatus: nil, error: nil)
        body(&s)
        statuses[id] = s
        lock.unlock()
        onUpdate(s)
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64, totalBytesSent: Int64,
        totalBytesExpectedToSend: Int64
    ) {
        mutate(task) {
            $0.state = "running"
            $0.bytesSent = totalBytesSent
            if totalBytesExpectedToSend > 0 { $0.totalBytes = totalBytesExpectedToSend }
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let http = (task.response as? HTTPURLResponse)?.statusCode
        mutate(task) {
            $0.httpStatus = http
            if let error {
                $0.state = "failed"
                $0.error = error.localizedDescription
            } else if let http, (200..<300).contains(http) {
                $0.state = "succeeded"
            } else {
                $0.state = "failed"
                $0.error = "HTTP \(http ?? 0)"
            }
        }
    }

    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        DispatchQueue.main.async {
            Self.backgroundSessionCompletionHandler?()
            Self.backgroundSessionCompletionHandler = nil
        }
    }
}
