import Foundation

/// Result of parsing an HTTP `Range` header against a plaintext resource of known size.
public enum ByteRangeResult: Equatable, Sendable {
    /// Inclusive `[start, end]`; `partial` is false when no Range header was supplied.
    case satisfiable(start: UInt64, end: UInt64, partial: Bool)
    case empty
    case notSatisfiable
}

/// RFC 9110 single-range parser matching the desktop loopback decryptor
/// (`bytes=a-b`, `bytes=a-`, `bytes=-suffix`; only the first range of a multi-range request is served).
public func parseByteRange(_ header: String?, totalSize: UInt64) -> ByteRangeResult {
    if totalSize == 0 { return .empty }
    guard let raw = header?.trimmingCharacters(in: .whitespaces), !raw.isEmpty else {
        return .satisfiable(start: 0, end: totalSize - 1, partial: false)
    }
    guard raw.lowercased().hasPrefix("bytes=") else { return .notSatisfiable }
    let spec = raw.dropFirst("bytes=".count)
    let first = spec.split(separator: ",", omittingEmptySubsequences: false).first.map {
        $0.trimmingCharacters(in: .whitespaces)
    } ?? ""
    guard let dash = first.firstIndex(of: "-") else { return .notSatisfiable }
    let startStr = String(first[first.startIndex..<dash])
    let endStr = String(first[first.index(after: dash)...])

    let start: UInt64
    let end: UInt64
    if startStr.isEmpty {
        guard let suffix = UInt64(endStr), suffix > 0 else { return .notSatisfiable }
        start = totalSize > suffix ? totalSize - suffix : 0
        end = totalSize - 1
    } else {
        guard let s = UInt64(startStr) else { return .notSatisfiable }
        start = s
        if endStr.isEmpty {
            end = totalSize - 1
        } else {
            guard let e = UInt64(endStr) else { return .notSatisfiable }
            end = min(e, totalSize - 1)
        }
    }
    if start > end || start >= totalSize { return .notSatisfiable }
    return .satisfiable(start: start, end: end, partial: true)
}
