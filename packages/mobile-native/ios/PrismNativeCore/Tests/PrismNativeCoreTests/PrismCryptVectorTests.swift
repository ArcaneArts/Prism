import CryptoKit
import Foundation
import XCTest

@testable import PrismNativeCore

/// Verifies the Swift PrismCrypt v1 port bit-for-bit against vectors produced by the Rust reference
/// implementation (`crates/prism-crypto/tests/cross_language_vectors.rs`).
struct CrossLanguageVector {
    let name: String
    let chunkSize: UInt32
    let key: [UInt8]
    let salt: [UInt8]
    let keyB64: String
    let saltB64: String
    let plaintextSize: Int
    let plaintextSha256: String
    let ciphertext: [UInt8]
    let ciphertextSha256: String
    let headerHex: String
    let nonces: [(UInt64, String)]
    let ranges: [[String: UInt64]]

    var plaintext: [UInt8] { patternPlaintext(plaintextSize) }

    var params: PrismDecryptionParams {
        PrismDecryptionParams(
            sourceObjectId: "00000000-0000-4000-8000-0000000000\(String(format: "%02d", Int(key[0])))",
            fileKeyBase64: keyB64, fileSaltBase64: saltB64, chunkSize: chunkSize,
            ciphertextSize: UInt64(ciphertext.count), plaintextSize: UInt64(plaintextSize))
    }
}

func patternPlaintext(_ len: Int) -> [UInt8] {
    (0..<len).map { UInt8(($0 * 31 + 7) % 251) }
}

func hex(_ bytes: [UInt8]) -> String { bytes.map { String(format: "%02x", $0) }.joined() }

func sha256Hex(_ bytes: [UInt8]) -> String { hex(Array(SHA256.hash(data: bytes))) }

func loadVectors(file: StaticString = #filePath) throws -> [CrossLanguageVector] {
    // Tests/PrismNativeCoreTests/<file> -> packages/mobile-native/test-vectors
    let url = URL(fileURLWithPath: "\(file)")
        .deletingLastPathComponent()  // PrismNativeCoreTests
        .deletingLastPathComponent()  // Tests
        .deletingLastPathComponent()  // PrismNativeCore
        .deletingLastPathComponent()  // ios
        .deletingLastPathComponent()  // mobile-native
        .appendingPathComponent("test-vectors/prismcrypt_v1_vectors.json")
    let root = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! [String: Any]
    XCTAssertEqual(root["format"] as? String, "PrismCrypt v1")
    return (root["vectors"] as! [[String: Any]]).map { v in
        let keyB64 = v["key_b64"] as! String
        let saltB64 = v["salt_b64"] as! String
        return CrossLanguageVector(
            name: v["name"] as! String,
            chunkSize: (v["chunk_size"] as! NSNumber).uint32Value,
            key: [UInt8](Data(base64Encoded: keyB64)!),
            salt: [UInt8](Data(base64Encoded: saltB64)!),
            keyB64: keyB64,
            saltB64: saltB64,
            plaintextSize: (v["plaintext_size"] as! NSNumber).intValue,
            plaintextSha256: v["plaintext_sha256_hex"] as! String,
            ciphertext: [UInt8](Data(base64Encoded: v["ciphertext_b64"] as! String)!),
            ciphertextSha256: v["ciphertext_sha256_hex"] as! String,
            headerHex: v["header_hex"] as! String,
            nonces: (v["nonces"] as! [[String: Any]]).map {
                (($0["chunk_index"] as! NSNumber).uint64Value, $0["nonce_hex"] as! String)
            },
            ranges: (v["ranges"] as! [[String: Any]]).map { r in
                r.mapValues { ($0 as! NSNumber).uint64Value }
            })
    }
}

final class PrismCryptVectorTests: XCTestCase {
    func testVectorsCoverExpectedCases() throws {
        let vectors = try loadVectors()
        XCTAssertEqual(vectors.count, 7)
        XCTAssertTrue(vectors.contains { $0.plaintextSize == 0 })
        XCTAssertTrue(vectors.contains { $0.chunkSize == PrismCrypt.defaultChunkSize && $0.plaintextSize > 65_536 })
    }

    func testHeaderAndNoncesMatchRust() throws {
        for v in try loadVectors() {
            let fk = try PrismCryptFileKey(key: v.key, salt: v.salt, chunkSize: v.chunkSize)
            XCTAssertEqual(hex(fk.header().raw), v.headerHex, v.name)
            let parsed = try PrismCryptHeader.parseAndVerify(Array(v.ciphertext[0..<64]), key: v.key)
            XCTAssertEqual(parsed.chunkSize, v.chunkSize, v.name)
            XCTAssertEqual(parsed.fileSalt, v.salt, v.name)
            for (idx, expected) in v.nonces {
                XCTAssertEqual(hex(PrismCrypt.deriveChunkNonce(salt: v.salt, chunkIndex: idx)), expected, "\(v.name) nonce \(idx)")
            }
        }
    }

    func testSwiftEncryptionIsBitIdenticalToRust() throws {
        for v in try loadVectors() {
            let fk = try PrismCryptFileKey(key: v.key, salt: v.salt, chunkSize: v.chunkSize)
            let plain = v.plaintext
            XCTAssertEqual(sha256Hex(plain), v.plaintextSha256, "\(v.name) plaintext pattern")
            let encrypted = try PrismCrypt.encryptAll(fileKey: fk, plaintext: plain)
            XCTAssertEqual(encrypted.count, v.ciphertext.count, v.name)
            XCTAssertEqual(sha256Hex(encrypted), v.ciphertextSha256, v.name)
            XCTAssertTrue(encrypted == v.ciphertext, "\(v.name): Swift ciphertext differs from Rust")
            XCTAssertEqual(
                PrismCrypt.ciphertextSize(forPlaintext: UInt64(plain.count), chunkSize: v.chunkSize),
                UInt64(v.ciphertext.count), v.name)
        }
    }

    func testSwiftDecryptsRustCiphertext() throws {
        for v in try loadVectors() {
            let fk = try PrismCryptFileKey(keyBase64: v.keyB64, saltBase64: v.saltB64, chunkSize: v.chunkSize)
            let decrypted = try PrismCrypt.decryptAll(fileKey: fk, ciphertext: v.ciphertext)
            XCTAssertEqual(decrypted.count, v.plaintextSize, v.name)
            XCTAssertEqual(sha256Hex(decrypted), v.plaintextSha256, v.name)
            XCTAssertEqual(
                try PrismCrypt.plaintextSize(forCiphertext: UInt64(v.ciphertext.count), chunkSize: v.chunkSize),
                UInt64(v.plaintextSize), v.name)
        }
    }

    func testRangePlansAndRangeDecryptionMatchRust() throws {
        var checked = 0
        for v in try loadVectors() {
            let fk = try PrismCryptFileKey(key: v.key, salt: v.salt, chunkSize: v.chunkSize)
            let header = fk.header()
            let plain = v.plaintext
            for r in v.ranges {
                let start = r["plaintext_start"]!, end = r["plaintext_end"]!
                let plan = try PrismCrypt.planRange(
                    plaintextStart: start, plaintextEnd: end, chunkSize: v.chunkSize,
                    ciphertextSize: UInt64(v.ciphertext.count))
                XCTAssertEqual(plan.firstChunk, r["first_chunk"], v.name)
                XCTAssertEqual(plan.lastChunk, r["last_chunk"], v.name)
                XCTAssertEqual(plan.totalChunks, r["total_chunks"], v.name)
                XCTAssertEqual(plan.ciphertextStart, r["ciphertext_start"], v.name)
                XCTAssertEqual(plan.ciphertextEnd, r["ciphertext_end"], v.name)
                XCTAssertEqual(UInt64(plan.leadingPlaintextOffset), r["leading_plaintext_offset"], v.name)
                let slice = Array(v.ciphertext[Int(plan.ciphertextStart)..<Int(plan.ciphertextEnd)])
                let out = try PrismCrypt.decryptRange(fileKey: fk, header: header, plan: plan, ciphertextChunks: slice)
                XCTAssertEqual(out, Array(plain[Int(start)..<Int(end)]), "\(v.name) [\(start),\(end))")
                checked += 1
            }
        }
        XCTAssertGreaterThan(checked, 20)
    }

    func testTamperingIsRejected() throws {
        let v = try loadVectors().first { $0.name == "multi_chunk_partial_tail" }!
        let fk = try PrismCryptFileKey(key: v.key, salt: v.salt, chunkSize: v.chunkSize)

        var badHeader = v.ciphertext
        badHeader[10] ^= 0x01
        XCTAssertThrowsError(try PrismCrypt.decryptAll(fileKey: fk, ciphertext: badHeader))

        var badTag = v.ciphertext
        badTag[badTag.count - 1] ^= 0x80
        XCTAssertThrowsError(try PrismCrypt.decryptAll(fileKey: fk, ciphertext: badTag)) { error in
            XCTAssertEqual(error as? PrismCryptError, .authenticationFailed(chunk: 4))
        }

        let stride = Int(v.chunkSize) + PrismCrypt.tagLength
        var swapped = v.ciphertext
        let c0 = Array(swapped[64..<(64 + stride)])
        let c1 = Array(swapped[(64 + stride)..<(64 + 2 * stride)])
        swapped.replaceSubrange(64..<(64 + stride), with: c1)
        swapped.replaceSubrange((64 + stride)..<(64 + 2 * stride), with: c0)
        XCTAssertThrowsError(try PrismCrypt.decryptAll(fileKey: fk, ciphertext: swapped))

        // Truncating at a chunk boundary must fail (final-chunk flag is authenticated).
        let truncated = Array(v.ciphertext[0..<(64 + 2 * stride)])
        XCTAssertThrowsError(try PrismCrypt.decryptAll(fileKey: fk, ciphertext: truncated))

        let wrongKey = try PrismCryptFileKey(key: [UInt8](repeating: 9, count: 32), salt: v.salt, chunkSize: v.chunkSize)
        XCTAssertThrowsError(try PrismCrypt.decryptAll(fileKey: wrongKey, ciphertext: v.ciphertext)) { error in
            XCTAssertEqual(error as? PrismCryptError, .headerMacMismatch)
        }
    }

    func testStreamingFileDecryptionMatchesVectors() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("prism-swift-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        for v in try loadVectors() {
            let fk = try PrismCryptFileKey(key: v.key, salt: v.salt, chunkSize: v.chunkSize)
            let input = dir.appendingPathComponent("\(v.name).enc")
            let output = dir.appendingPathComponent("\(v.name).bin")
            try Data(v.ciphertext).write(to: input)
            let written = try PrismCrypt.decryptFile(fileKey: fk, input: input, output: output)
            XCTAssertEqual(written, UInt64(v.plaintextSize), v.name)
            XCTAssertEqual(sha256Hex([UInt8](try Data(contentsOf: output))), v.plaintextSha256, v.name)
        }
    }

    func testByteRangeParsingMatchesDesktopSemantics() {
        XCTAssertEqual(parseByteRange(nil, totalSize: 100), .satisfiable(start: 0, end: 99, partial: false))
        XCTAssertEqual(parseByteRange("bytes=0-", totalSize: 100), .satisfiable(start: 0, end: 99, partial: true))
        XCTAssertEqual(parseByteRange("bytes=10-20", totalSize: 100), .satisfiable(start: 10, end: 20, partial: true))
        XCTAssertEqual(parseByteRange("bytes=90-500", totalSize: 100), .satisfiable(start: 90, end: 99, partial: true))
        XCTAssertEqual(parseByteRange("bytes=-10", totalSize: 100), .satisfiable(start: 90, end: 99, partial: true))
        XCTAssertEqual(parseByteRange("bytes=-500", totalSize: 100), .satisfiable(start: 0, end: 99, partial: true))
        XCTAssertEqual(parseByteRange("bytes=5-9, 20-30", totalSize: 100), .satisfiable(start: 5, end: 9, partial: true))
        XCTAssertEqual(parseByteRange("bytes=100-", totalSize: 100), .notSatisfiable)
        XCTAssertEqual(parseByteRange("bytes=20-10", totalSize: 100), .notSatisfiable)
        XCTAssertEqual(parseByteRange("bytes=-0", totalSize: 100), .notSatisfiable)
        XCTAssertEqual(parseByteRange("items=0-1", totalSize: 100), .notSatisfiable)
        XCTAssertEqual(parseByteRange("bytes=0-1", totalSize: 0), .empty)
    }

    func testDecryptionParamsParseWorkerDto() throws {
        let json: [String: Any] = [
            "source_object_id": "1b4e28ba-2fa1-11d2-883f-0016d3cca427",
            "file_key_b64": Data(repeating: 1, count: 32).base64EncodedString(),
            "file_salt_b64": Data(repeating: 2, count: 32).base64EncodedString(),
            "chunk_size_bytes": 65536,
            "ciphertext_size_bytes": 1104,
            "plaintext_size_bytes": 1024,
            "cipher_suite": "aes256_gcm_v1",
        ]
        let p = try PrismDecryptionParams(json: json)
        XCTAssertEqual(p.chunkSize, 65536)
        XCTAssertEqual(p.vaultFileName, "1b4e28ba-2fa1-11d2-883f-0016d3cca427.bin")
        XCTAssertNoThrow(try p.fileKey())

        var traversal = json
        traversal["source_object_id"] = "../../etc/passwd"
        XCTAssertEqual(try PrismDecryptionParams(json: traversal).vaultFileName, "etcpasswd.bin")

        var badSuite = json
        badSuite["cipher_suite"] = "chacha"
        XCTAssertThrowsError(try PrismDecryptionParams(json: badSuite))
    }
}
