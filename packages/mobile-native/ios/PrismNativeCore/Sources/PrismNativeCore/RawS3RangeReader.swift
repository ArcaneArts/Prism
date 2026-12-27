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

struct StorageObject: Equatable {
    let size: UInt64
    let etag: String?
}

final class StorageRange: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    typealias Result = (object: StorageObject, bytes: Data)
    private let range: Range<UInt64>
    private let ciphertextSize: UInt64?
    private var bodyLength: Int
    private var object: StorageObject?
    private var status: Int?
    private var bytes = Data()
    private var completion: CheckedContinuation<Result?, Error>?

    init(_ range: Range<UInt64>, ciphertextSize: UInt64? = nil) {
        self.range = range
        self.ciphertextSize = ciphertextSize
        self.bodyLength = range.count
    }

    private var offsets: String { "\(range.lowerBound)-\(range.upperBound - 1)" }

    func load(_ url: URL, configuration: URLSessionConfiguration = .ephemeral) async throws -> Result? {
        let timeout = ciphertextSize == nil ? 15 : configuration.timeoutIntervalForRequest
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalAndRemoteCacheData, timeoutInterval: timeout)
        request.setValue("bytes=\(offsets)", forHTTPHeaderField: "Range")
        request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
        let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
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
        if status == 206, let header = http?.value(forHTTPHeaderField: "Content-Range"),
           let total = header.split(separator: "/").last.flatMap({ UInt64($0) }), total >= range.upperBound,
           header == "bytes \(offsets)/\(total)", ciphertextSize == nil || ciphertextSize == total {
            object = StorageObject(size: total, etag: http?.value(forHTTPHeaderField: "ETag"))
        } else if status == 200, let ciphertextSize, ciphertextSize <= 1 << 20, range.upperBound <= ciphertextSize {
            // Keep the small-file fallback, but never download a movie for one seek.
            bodyLength = Int(ciphertextSize)
            object = StorageObject(size: ciphertextSize, etag: nil)
        } else {
            return completionHandler(.cancel)
        }
        if response.expectedContentLength >= 0 && response.expectedContentLength != bodyLength {
            object = nil
            return completionHandler(.cancel)
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard object != nil, data.count <= bodyLength - bytes.count else {
            object = nil
            return dataTask.cancel()
        }
        bytes.append(data)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        defer { completion = nil }
        if status == 401 || status == 403 {
            completion?.resume(returning: nil)
        } else if let object, error == nil, bytes.count == bodyLength {
            if status == 200 {
                bytes = bytes.subdata(in: Int(range.lowerBound)..<Int(range.upperBound))
            }
            completion?.resume(returning: (object, bytes))
        } else if let error, status == nil || object != nil {
            completion?.resume(throwing: error)
        } else if ciphertextSize != nil {
            completion?.resume(throwing: PrismCryptError.io("Storage did not return the requested range"))
        } else {
            completion?.resume(throwing: CarPlaybackError.cannotPlay)
        }
    }
}
