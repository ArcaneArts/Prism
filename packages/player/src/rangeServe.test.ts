import { describe, expect, it } from "vitest";
import { parseByteRange, serveDecryptedRange, type PlaintextRangeReader } from "./rangeServe";
import { PRISM_CRYPT_DEFAULT_CHUNK_SIZE, bytesToBase64, encryptAllWebCrypto } from "./prismcrypt";
import { EncryptedS3RangeReader } from "./readerTransport";

function memoryReader(bytes: Uint8Array): PlaintextRangeReader {
  return { plaintextLength: bytes.length, readRange: async (b, e) => bytes.slice(b, e) };
}

describe("parseByteRange", () => {
  it("handles closed, open-ended, suffix and bad ranges", () => {
    expect(parseByteRange("bytes=0-99", 1000)).toEqual([0, 100]);
    expect(parseByteRange("bytes=900-5000", 1000)).toEqual([900, 1000]);
    expect(parseByteRange("bytes=100-", 1000, 50)).toEqual([100, 150]);
    expect(parseByteRange("bytes=-10", 1000)).toEqual([990, 1000]);
    expect(parseByteRange("bytes=1000-", 1000)).toBe("unsatisfiable");
    expect(parseByteRange("bytes=-0", 1000)).toBe("unsatisfiable");
    expect(parseByteRange(null, 1000)).toBeNull();
    expect(parseByteRange("items=0-1", 1000)).toBeNull();
    expect(parseByteRange("bytes=0-1,5-6", 1000)).toBeNull();
  });
});

describe("serveDecryptedRange", () => {
  const bytes = new Uint8Array(5000).map((_, i) => i % 251);

  it("answers 206 with Content-Range, 200 without a range, 416 past the end", async () => {
    const r = await serveDecryptedRange(memoryReader(bytes), "bytes=10-19", "video/mp4");
    expect(r.status).toBe(206);
    expect(r.headers["Content-Range"]).toBe("bytes 10-19/5000");
    expect(r.headers["Content-Length"]).toBe("10");
    expect(r.body).toEqual(bytes.slice(10, 20));

    const whole = await serveDecryptedRange(memoryReader(bytes), null, "video/mp4");
    expect(whole.status).toBe(200);
    expect(whole.body.length).toBe(5000);

    const past = await serveDecryptedRange(memoryReader(bytes), "bytes=6000-", "video/mp4");
    expect(past.status).toBe(416);
    expect(past.headers["Content-Range"]).toBe("bytes */5000");
  });

  it("caps open-ended requests so a movie streams in slices", async () => {
    const r = await serveDecryptedRange(memoryReader(bytes), "bytes=1000-", "video/mp4", 512);
    expect(r.headers["Content-Range"]).toBe("bytes 1000-1511/5000");
  });

  it("streams an encrypted file with a bounded chunk cache", async () => {
    const plain = new Uint8Array(6 * PRISM_CRYPT_DEFAULT_CHUNK_SIZE + 123).map((_, i) => (i * 13) & 0xff);
    const keyB64 = bytesToBase64(new Uint8Array(32).fill(7));
    const saltB64 = bytesToBase64(new Uint8Array(32).fill(9));
    const ct = await encryptAllWebCrypto(keyB64, saltB64, PRISM_CRYPT_DEFAULT_CHUNK_SIZE, plain);
    const fetchRange: typeof fetch = async (_u, init) => {
      const m = new Headers(init?.headers).get("Range")!.match(/bytes=(\d+)-(\d+)/)!;
      return new Response(ct.slice(Number(m[1]), Number(m[2]) + 1), { status: 206 });
    };
    const reader = new EncryptedS3RangeReader(
      "http://s3.local/movie",
      {
        source_object_id: "01900000-0000-7000-8000-000000000002",
        cipher_suite: "aes256_gcm_v1",
        chunk_size_bytes: PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
        plaintext_size_bytes: plain.length,
        ciphertext_size_bytes: ct.length,
        file_salt_b64: saltB64,
        file_key_b64: keyB64,
      },
      fetchRange,
      { maxCachedChunks: 2 },
    );
    const span = PRISM_CRYPT_DEFAULT_CHUNK_SIZE;
    let pos = 0;
    const out = new Uint8Array(plain.length);
    while (pos < plain.length) {
      const r = await serveDecryptedRange(reader, `bytes=${pos}-`, "video/mp4", span);
      expect(r.status).toBe(206);
      out.set(r.body, pos);
      pos += r.body.length;
      expect(reader.cachedChunks).toBeLessThanOrEqual(2);
    }
    expect(out).toEqual(plain);
    const wide = await reader.readRange(0, 4 * span);
    expect(wide).toEqual(plain.slice(0, 4 * span));
    expect(reader.cachedChunks).toBeLessThanOrEqual(2);
  });

  it("keeps cached bytes for a pending read while a seek replaces the cache", async () => {
    const key = bytesToBase64(new Uint8Array(32).fill(4));
    const salt = bytesToBase64(new Uint8Array(32).fill(8));
    const plain = new Uint8Array(3 * 1024).map((_, index) => index % 251);
    const encrypted = await encryptAllWebCrypto(key, salt, 1024, plain);
    let release = () => {};
    const held = new Promise<void>(resolve => { release = resolve; });
    const reader = new EncryptedS3RangeReader("https://storage.example/file", {
      source_object_id: "01900000-0000-7000-8000-000000000003", cipher_suite: "aes256_gcm_v1",
      chunk_size_bytes: 1024, plaintext_size_bytes: plain.length, ciphertext_size_bytes: encrypted.length,
      file_key_b64: key, file_salt_b64: salt,
    }, async (_, init) => {
      const range = new Headers(init?.headers).get("range");
      const match = range?.match(/^bytes=(\d+)-(\d+)$/);
      if (!match) throw new Error("missing range");
      const start = Number(match[1]);
      if (start === 64 + 1040) await held;
      return new Response(encrypted.slice(start, Number(match[2]) + 1), { status: 206 });
    }, { maxCachedChunks: 1 });
    await reader.readRange(0, 1);
    const pending = reader.readRange(0, 1200);
    await reader.readRange(2048, 2200);
    release();
    expect(await pending).toEqual(plain.slice(0, 1200));
    expect(reader.cachedChunks).toBe(1);
  });
});
