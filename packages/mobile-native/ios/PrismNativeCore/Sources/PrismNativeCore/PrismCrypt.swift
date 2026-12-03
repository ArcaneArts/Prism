import CryptoKit
import Foundation

/// Swift port of the Rust reference `prism-crypto::prismcrypt` (`PrismCrypt v1`).
///
/// File layout: `[64-byte header][chunk 0 ct+tag][chunk 1 ct+tag]...`
/// - Header: `"PRSMENC1" | version(1) | suite(1) | chunk_size(u32 LE) | reserved(u16) | salt(32) | HMAC-SHA256(key, header[0..48])[0..16]`
/// - Chunk nonce: `SHA-256("prismcrypt-v1-nonce" || salt || chunk_index(u64 LE))[0..12]`
/// - Chunk AAD: `header(64) || chunk_index(u64 LE) || is_final(1)`
public enum PrismCrypt {
    public static let magic: [UInt8] = Array("PRSMENC1".utf8)
    public static let version: UInt8 = 0x01
    public static let cipherSuiteAes256GcmV1: UInt8 = 0x01
    public static let headerLength = 64
    public static let tagLength = 16
    public static let defaultChunkSize: UInt32 = 65_536
    static let nonceDomain: [UInt8] = Array("prismcrypt-v1-nonce".utf8)
}

public enum PrismCryptError: Error, Equatable, CustomStringConvertible {
    case invalidKey(String)
    case invalidHeader(String)
    case headerMacMismatch
    case authenticationFailed(chunk: UInt64)
    case invalidCiphertextSize(String)
    case rangeNotSatisfiable(String)
    case io(String)

    public var description: String {
        switch self {
        case .invalidKey(let m): return "invalid PrismCrypt key: \(m)"
        case .invalidHeader(let m): return "invalid PrismCrypt header: \(m)"
        case .headerMacMismatch: return "PrismCrypt header MAC verification failed"
        case .authenticationFailed(let c): return "AES-256-GCM authentication failed at chunk \(c)"
        case .invalidCiphertextSize(let m): return "invalid ciphertext size: \(m)"
        case .rangeNotSatisfiable(let m): return "range not satisfiable: \(m)"
        case .io(let m): return "I/O error: \(m)"
        }
    }
}

/// Per-file AES-256-GCM key + nonce salt.
public struct PrismCryptFileKey: Sendable {
    public let key: [UInt8]
    public let salt: [UInt8]
    public let chunkSize: UInt32

    public init(key: [UInt8], salt: [UInt8], chunkSize: UInt32) throws {
        guard key.count == 32 else { throw PrismCryptError.invalidKey("AES-256 key must be 32 bytes") }
        guard salt.count == 32 else { throw PrismCryptError.invalidKey("file salt must be 32 bytes") }
        guard chunkSize > 0 else { throw PrismCryptError.invalidKey("chunk_size must be > 0") }
        self.key = key
        self.salt = salt
        self.chunkSize = chunkSize
    }

    public init(keyBase64: String, saltBase64: String, chunkSize: UInt32) throws {
        guard let k = Data(base64Encoded: keyBase64), let s = Data(base64Encoded: saltBase64) else {
            throw PrismCryptError.invalidKey("key/salt are not valid base64")
        }
        try self.init(key: [UInt8](k), salt: [UInt8](s), chunkSize: chunkSize)
    }

    var symmetricKey: SymmetricKey { SymmetricKey(data: key) }

    public func header() -> PrismCryptHeader { PrismCryptHeader.build(self) }
}

public struct PrismCryptHeader: Equatable, Sendable {
    public let raw: [UInt8]
    public let chunkSize: UInt32
    public let fileSalt: [UInt8]

    public static func build(_ fileKey: PrismCryptFileKey) -> PrismCryptHeader {
        var raw = [UInt8](repeating: 0, count: PrismCrypt.headerLength)
        raw.replaceSubrange(0..<8, with: PrismCrypt.magic)
        raw[8] = PrismCrypt.version
        raw[9] = PrismCrypt.cipherSuiteAes256GcmV1
        raw.replaceSubrange(10..<14, with: leBytes(fileKey.chunkSize))
        raw.replaceSubrange(16..<48, with: fileKey.salt)
        let mac = headerMac(key: fileKey.key, prefix: Array(raw[0..<48]))
        raw.replaceSubrange(48..<64, with: mac)
        return PrismCryptHeader(raw: raw, chunkSize: fileKey.chunkSize, fileSalt: fileKey.salt)
    }

    public static func parseAndVerify(_ raw: [UInt8], key: [UInt8]) throws -> PrismCryptHeader {
        guard raw.count == PrismCrypt.headerLength else {
            throw PrismCryptError.invalidHeader("expected \(PrismCrypt.headerLength) bytes, got \(raw.count)")
        }
        guard Array(raw[0..<8]) == PrismCrypt.magic else { throw PrismCryptError.invalidHeader("bad magic") }
        guard raw[8] == PrismCrypt.version else { throw PrismCryptError.invalidHeader("unsupported version \(raw[8])") }
        guard raw[9] == PrismCrypt.cipherSuiteAes256GcmV1 else {
            throw PrismCryptError.invalidHeader("unsupported cipher suite \(raw[9])")
        }
        let chunkSize = UInt32(raw[10]) | UInt32(raw[11]) << 8 | UInt32(raw[12]) << 16 | UInt32(raw[13]) << 24
        guard chunkSize > 0 else { throw PrismCryptError.invalidHeader("zero chunk_size") }
        let expected = headerMac(key: key, prefix: Array(raw[0..<48]))
        guard constantTimeEquals(expected, Array(raw[48..<64])) else { throw PrismCryptError.headerMacMismatch }
        return PrismCryptHeader(raw: raw, chunkSize: chunkSize, fileSalt: Array(raw[16..<48]))
    }

    static func headerMac(key: [UInt8], prefix: [UInt8]) -> [UInt8] {
        let code = HMAC<SHA256>.authenticationCode(for: prefix, using: SymmetricKey(data: key))
        return Array(Array(code)[0..<16])
    }
}

/// Plaintext `[start, end)` → chunk-aligned ciphertext byte range mapping.
public struct PrismCryptRangePlan: Equatable, Sendable {
    public let firstChunk: UInt64
    public let lastChunk: UInt64
    public let totalChunks: UInt64
    public let ciphertextStart: UInt64
    /// Exclusive.
    public let ciphertextEnd: UInt64
    public let leadingPlaintextOffset: Int
    public let expectedPlaintextLength: Int
}

extension PrismCrypt {
    public static func deriveChunkNonce(salt: [UInt8], chunkIndex: UInt64) -> [UInt8] {
        var hasher = SHA256()
        hasher.update(data: nonceDomain)
        hasher.update(data: salt)
        hasher.update(data: leBytes(chunkIndex))
        return Array(Array(hasher.finalize())[0..<12])
    }

    static func chunkAad(header: PrismCryptHeader, chunkIndex: UInt64, isFinal: Bool) -> [UInt8] {
        header.raw + leBytes(chunkIndex) + [isFinal ? 1 : 0]
    }

    public static func encryptChunk(
        fileKey: PrismCryptFileKey, header: PrismCryptHeader, chunkIndex: UInt64, isFinal: Bool, plaintext: [UInt8]
    ) throws -> [UInt8] {
        guard plaintext.count <= Int(fileKey.chunkSize) else {
            throw PrismCryptError.invalidCiphertextSize("plaintext chunk exceeds chunk_size")
        }
        let nonce = try AES.GCM.Nonce(data: deriveChunkNonce(salt: fileKey.salt, chunkIndex: chunkIndex))
        let sealed = try AES.GCM.seal(
            plaintext, using: fileKey.symmetricKey, nonce: nonce,
            authenticating: chunkAad(header: header, chunkIndex: chunkIndex, isFinal: isFinal))
        return Array(sealed.ciphertext) + Array(sealed.tag)
    }

    public static func decryptChunk(
        fileKey: PrismCryptFileKey, header: PrismCryptHeader, chunkIndex: UInt64, isFinal: Bool,
        ciphertextWithTag: ArraySlice<UInt8>
    ) throws -> [UInt8] {
        guard ciphertextWithTag.count >= tagLength else { throw PrismCryptError.authenticationFailed(chunk: chunkIndex) }
        let split = ciphertextWithTag.endIndex - tagLength
        do {
            let box = try AES.GCM.SealedBox(
                nonce: AES.GCM.Nonce(data: deriveChunkNonce(salt: fileKey.salt, chunkIndex: chunkIndex)),
                ciphertext: ciphertextWithTag[ciphertextWithTag.startIndex..<split],
                tag: ciphertextWithTag[split...])
            let plain = try AES.GCM.open(
                box, using: fileKey.symmetricKey,
                authenticating: chunkAad(header: header, chunkIndex: chunkIndex, isFinal: isFinal))
            return Array(plain)
        } catch {
            throw PrismCryptError.authenticationFailed(chunk: chunkIndex)
        }
    }

    public static func ciphertextSize(forPlaintext size: UInt64, chunkSize: UInt32) -> UInt64 {
        let h = UInt64(headerLength), t = UInt64(tagLength), p = UInt64(chunkSize)
        if size == 0 { return h + t }
        let chunks = (size + p - 1) / p
        return h + size + chunks * t
    }

    public static func plaintextSize(forCiphertext size: UInt64, chunkSize: UInt32) throws -> UInt64 {
        let h = UInt64(headerLength), t = UInt64(tagLength)
        let stride = UInt64(chunkSize) + t
        guard size >= h + t else {
            throw PrismCryptError.invalidCiphertextSize("too short to contain header and final tag")
        }
        let body = size - h
        let rem = body % stride
        if rem != 0 && rem < t {
            throw PrismCryptError.invalidCiphertextSize("partial trailing chunk smaller than auth tag")
        }
        let chunks = (body + stride - 1) / stride
        return body - chunks * t
    }

    /// Maps plaintext `[start, end)` to chunk-aligned ciphertext bytes (mirrors Rust `map_plaintext_range_to_ciphertext`).
    public static func planRange(
        plaintextStart start: UInt64, plaintextEnd end: UInt64, chunkSize: UInt32, ciphertextSize: UInt64
    ) throws -> PrismCryptRangePlan {
        let total = try plaintextSize(forCiphertext: ciphertextSize, chunkSize: chunkSize)
        guard start <= end, end <= total else {
            throw PrismCryptError.rangeNotSatisfiable("[\(start), \(end)) exceeds plaintext length \(total)")
        }
        let h = UInt64(headerLength), p = UInt64(chunkSize)
        let stride = p + UInt64(tagLength)
        let totalChunks = (ciphertextSize - h + stride - 1) / stride
        if start == end {
            return PrismCryptRangePlan(
                firstChunk: 0, lastChunk: 0, totalChunks: totalChunks, ciphertextStart: h, ciphertextEnd: h,
                leadingPlaintextOffset: 0, expectedPlaintextLength: 0)
        }
        let first = start / p
        let last = (end - 1) / p
        return PrismCryptRangePlan(
            firstChunk: first, lastChunk: last, totalChunks: totalChunks,
            ciphertextStart: h + first * stride,
            ciphertextEnd: min(ciphertextSize, h + (last + 1) * stride),
            leadingPlaintextOffset: Int(start - first * p),
            expectedPlaintextLength: Int(end - start))
    }

    /// Decrypts the chunk-aligned ciphertext bytes fetched for `plan` and returns exactly the requested plaintext.
    public static func decryptRange(
        fileKey: PrismCryptFileKey, header: PrismCryptHeader, plan: PrismCryptRangePlan, ciphertextChunks: [UInt8]
    ) throws -> [UInt8] {
        if plan.expectedPlaintextLength == 0 { return [] }
        let expectedLength = Int(plan.ciphertextEnd - plan.ciphertextStart)
        guard ciphertextChunks.count == expectedLength else {
            throw PrismCryptError.invalidCiphertextSize(
                "ciphertext slice length mismatch: got \(ciphertextChunks.count), expected \(expectedLength)")
        }
        let stride = Int(header.chunkSize) + tagLength
        var assembled = [UInt8]()
        assembled.reserveCapacity(plan.expectedPlaintextLength + Int(header.chunkSize))
        var offset = 0
        var idx = plan.firstChunk
        while idx <= plan.lastChunk {
            let isFinal = idx + 1 == plan.totalChunks
            let remaining = ciphertextChunks.count - offset
            let len = isFinal ? remaining : min(stride, remaining)
            assembled += try decryptChunk(
                fileKey: fileKey, header: header, chunkIndex: idx, isFinal: isFinal,
                ciphertextWithTag: ciphertextChunks[offset..<(offset + len)])
            offset += len
            idx += 1
        }
        let s = plan.leadingPlaintextOffset
        let e = s + plan.expectedPlaintextLength
        guard e <= assembled.count else {
            throw PrismCryptError.invalidCiphertextSize("decrypted assembly shorter than requested range")
        }
        return Array(assembled[s..<e])
    }

    public static func encryptAll(fileKey: PrismCryptFileKey, plaintext: [UInt8]) throws -> [UInt8] {
        let header = fileKey.header()
        var out = header.raw
        out.reserveCapacity(Int(ciphertextSize(forPlaintext: UInt64(plaintext.count), chunkSize: fileKey.chunkSize)))
        if plaintext.isEmpty {
            out += try encryptChunk(fileKey: fileKey, header: header, chunkIndex: 0, isFinal: true, plaintext: [])
            return out
        }
        let cs = Int(fileKey.chunkSize)
        let total = (plaintext.count + cs - 1) / cs
        for i in 0..<total {
            let s = i * cs
            let e = min(plaintext.count, s + cs)
            out += try encryptChunk(
                fileKey: fileKey, header: header, chunkIndex: UInt64(i), isFinal: i + 1 == total,
                plaintext: Array(plaintext[s..<e]))
        }
        return out
    }

    public static func decryptAll(fileKey: PrismCryptFileKey, ciphertext: [UInt8]) throws -> [UInt8] {
        guard ciphertext.count >= headerLength + tagLength else {
            throw PrismCryptError.invalidCiphertextSize("buffer too short")
        }
        let header = try PrismCryptHeader.parseAndVerify(Array(ciphertext[0..<headerLength]), key: fileKey.key)
        let plainLen = try plaintextSize(forCiphertext: UInt64(ciphertext.count), chunkSize: header.chunkSize)
        if plainLen == 0 {
            _ = try decryptChunk(
                fileKey: fileKey, header: header, chunkIndex: 0, isFinal: true,
                ciphertextWithTag: ciphertext[headerLength...])
            return []
        }
        let plan = try planRange(
            plaintextStart: 0, plaintextEnd: plainLen, chunkSize: header.chunkSize,
            ciphertextSize: UInt64(ciphertext.count))
        return try decryptRange(
            fileKey: fileKey, header: header, plan: plan,
            ciphertextChunks: Array(ciphertext[Int(plan.ciphertextStart)..<Int(plan.ciphertextEnd)]))
    }

    /// Streams a `PrismCrypt v1` ciphertext file into a plaintext file one chunk at a time
    /// (constant memory, suitable for multi-GB offline downloads). Returns the plaintext size.
    @discardableResult
    public static func decryptFile(fileKey: PrismCryptFileKey, input: URL, output: URL) throws -> UInt64 {
        let attrs = try FileManager.default.attributesOfItem(atPath: input.path)
        let ciphertextSize = (attrs[.size] as? NSNumber)?.uint64Value ?? 0
        let reader = try FileHandle(forReadingFrom: input)
        defer { try? reader.close() }
        let headerBytes = [UInt8](try reader.read(upToCount: headerLength) ?? Data())
        let header = try PrismCryptHeader.parseAndVerify(headerBytes, key: fileKey.key)
        let plainTotal = try plaintextSize(forCiphertext: ciphertextSize, chunkSize: header.chunkSize)

        FileManager.default.createFile(atPath: output.path, contents: nil)
        let writer = try FileHandle(forWritingTo: output)
        defer { try? writer.close() }

        let stride = Int(header.chunkSize) + tagLength
        let totalChunks: UInt64 = plainTotal == 0 ? 1 : (plainTotal + UInt64(header.chunkSize) - 1) / UInt64(header.chunkSize)
        var written: UInt64 = 0
        for idx in 0..<totalChunks {
            let chunk = [UInt8](try reader.read(upToCount: stride) ?? Data())
            let plain = try decryptChunk(
                fileKey: fileKey, header: header, chunkIndex: idx, isFinal: idx + 1 == totalChunks,
                ciphertextWithTag: chunk[...])
            try writer.write(contentsOf: plain)
            written += UInt64(plain.count)
        }
        if let trailing = try reader.read(upToCount: 1), !trailing.isEmpty {
            throw PrismCryptError.invalidCiphertextSize("trailing bytes after final chunk")
        }
        guard written == plainTotal else {
            throw PrismCryptError.invalidCiphertextSize("decrypted \(written) bytes, expected \(plainTotal)")
        }
        return written
    }
}

@inline(__always)
func leBytes<T: FixedWidthInteger>(_ value: T) -> [UInt8] {
    withUnsafeBytes(of: value.littleEndian) { Array($0) }
}

func constantTimeEquals(_ a: [UInt8], _ b: [UInt8]) -> Bool {
    guard a.count == b.count else { return false }
    var diff: UInt8 = 0
    for i in 0..<a.count { diff |= a[i] ^ b[i] }
    return diff == 0
}
