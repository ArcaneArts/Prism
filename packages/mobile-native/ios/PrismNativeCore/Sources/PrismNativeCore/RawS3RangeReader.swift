import Foundation

struct RawS3RangeReader: PlaintextRangeReader {
    private let link: S3PlaybackLink
    private let active: @Sendable () async -> Bool
    private let original: StorageObject
    var size: UInt64 { original.size }

    init(link: S3PlaybackLink, active: @escaping @Sendable () async -> Bool) async throws {
        self.link = link
        self.active = active
        original = try await link.fetch { url in
            guard await active() else { throw CarBrowseError.notSignedIn }
            return try await StorageRange(0..<1).load(url)?.object
        }
        guard await active() else { throw CarBrowseError.notSignedIn }
    }

    func read(start: UInt64, endExclusive: UInt64) async throws -> [UInt8] {
        if start == endExclusive { return [] }
        guard start < endExclusive, endExclusive <= size else { throw CarPlaybackError.cannotPlay }
        let bytes: Data = try await link.fetch { url in
            guard await active() else { throw CarBrowseError.notSignedIn }
            guard let result = try await StorageRange(start..<endExclusive).load(url) else { return nil }
            guard result.object == original else { throw CarPlaybackError.cannotPlay }
            return result.bytes
        }
        guard await active() else { throw CarBrowseError.notSignedIn }
        return [UInt8](bytes)
    }
}

private struct StorageObject: Equatable {
    let size: UInt64
    let etag: String?
}

private final class StorageRange: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    typealias Result = (object: StorageObject, bytes: Data)
    private let range: Range<UInt64>
    private var object: StorageObject?
    private var status: Int?
    private var bytes = Data()
    private var completion: CheckedContinuation<Result?, Error>?

    init(_ range: Range<UInt64>) { self.range = range }

    private var offsets: String { "\(range.lowerBound)-\(range.upperBound - 1)" }

    func load(_ url: URL) async throws -> Result? {
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        request.setValue("bytes=\(offsets)", forHTTPHeaderField: "Range")
        request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
        let session = URLSession(configuration: .ephemeral, delegate: self, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let box = TaskBox()
        return try await withTaskCancellationHandler {
            try Task.checkCancellation()
            return try await withCheckedThrowingContinuation { continuation in
                completion = continuation
                box.start(session.dataTask(with: request))
            }
        } onCancel: { box.cancel() }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        let http = response as? HTTPURLResponse
        status = http?.statusCode
        guard status == 206, let header = http?.value(forHTTPHeaderField: "Content-Range"),
              let total = header.split(separator: "/").last.flatMap({ UInt64($0) }), total >= range.upperBound,
              header == "bytes \(offsets)/\(total)" else { return completionHandler(.cancel) }
        object = StorageObject(size: total, etag: http?.value(forHTTPHeaderField: "ETag"))
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard data.count <= range.count - bytes.count else {
            object = nil
            return dataTask.cancel()
        }
        bytes.append(data)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        defer { completion = nil }
        if status == 401 || status == 403 {
            completion?.resume(returning: nil)
        } else if status != nil && object == nil {
            completion?.resume(throwing: CarPlaybackError.cannotPlay)
        } else if let object, error == nil, bytes.count == range.count {
            completion?.resume(returning: (object, bytes))
        } else {
            completion?.resume(throwing: error ?? CarPlaybackError.cannotPlay)
        }
    }
}
