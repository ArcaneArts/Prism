import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { vectors } from "../../mobile-native/test-vectors/prismcrypt_v1_vectors.json";
import {
  bytesToBase64,
  ciphertextSizeForPlaintext,
  decryptAllWebCrypto,
  encryptAllWebCrypto,
  encryptFilePartsWebCrypto,
  fetchBytes,
  fetchCiphertext,
  isInterruptedS3Read,
  DirectS3TransportError,
  mapPlaintextRangeToCiphertext,
} from "./prismcrypt";

describe("PrismCrypt v1 WebCrypto AES-256-GCM", () => {
  it.each(vectors)("streams $name exactly like Rust across split headers, chunks and tags", async (vector) => {
    const bytes = Uint8Array.from({ length: vector.plaintext_size }, (_value, index) => (index * 31 + 7) % 251);
    const file = new Blob([bytes]);
    const params = {
      file_key_b64: vector.key_b64, file_salt_b64: vector.salt_b64, chunk_size_bytes: vector.chunk_size,
    };
    for (const partSize of [63, 64 + vector.chunk_size + 9, vector.ciphertext_size]) {
      const parts: Blob[] = [];
      for await (const part of encryptFilePartsWebCrypto(file, params, partSize)) parts.push(part);
      expect(parts).toHaveLength(Math.ceil(vector.ciphertext_size / partSize));
      expect(parts.slice(0, -1).every(part => part.size === partSize)).toBe(true);
      const stored = new Uint8Array(await new Blob(parts).arrayBuffer());
      expect(bytesToBase64(stored)).toBe(vector.ciphertext_b64);
    }
  });

  it("does not read ahead while a transfer is stalled or after it stops", async () => {
    const reads: number[] = [];
    class RecordingBlob extends Blob {
      override slice(start?: number, end?: number) {
        const piece = super.slice(start, end);
        reads.push(piece.size);
        return piece;
      }
    }
    const file = new RecordingBlob([new Uint8Array(3 * 1024 ** 2)]);
    const params = {
      file_key_b64: bytesToBase64(new Uint8Array(32)), file_salt_b64: bytesToBase64(new Uint8Array(32)),
      chunk_size_bytes: 65536,
    };
    const parts = encryptFilePartsWebCrypto(file, params, 1024 ** 2);
    expect(reads).toEqual([]);
    const first = await parts.next();
    expect(first.value).toHaveProperty("size", 1024 ** 2);
    expect(reads).toEqual([1024 ** 2]);
    await parts.return(undefined);
    expect(reads).toEqual([1024 ** 2]);
  });

  it("encrypts and decrypts boundary sizes accurately", async () => {
    const key = new Uint8Array(32).fill(7);
    const salt = new Uint8Array(32).fill(11);
    const keyB64 = bytesToBase64(key);
    const saltB64 = bytesToBase64(salt);

    for (const size of [0, 1, 16, 1023, 1024, 1025, 3500]) {
      const plain = new Uint8Array(size);
      for (let i = 0; i < size; i++) plain[i] = (i * 29 + 3) % 251;

      const ct = await encryptAllWebCrypto(keyB64, saltB64, 1024, plain);
      expect(ct.length).toBe(ciphertextSizeForPlaintext(size, 1024));

      const dec = await decryptAllWebCrypto(
        {
          file_key_b64: keyB64,
          file_salt_b64: saltB64,
          chunk_size_bytes: 1024,
        },
        ct
      );
      expect(dec).toEqual(plain);
    }
  });

  it("rejects tampered ciphertext", async () => {
    const keyB64 = bytesToBase64(new Uint8Array(32).fill(5));
    const saltB64 = bytesToBase64(new Uint8Array(32).fill(9));
    const plain = new TextEncoder().encode("Prism encrypted S3 stream payload");
    const ct = await encryptAllWebCrypto(keyB64, saltB64, 65536, plain);
    const last = ct.length - 1;
    ct[last] = (ct[last] ?? 0) ^ 0xff;
    await expect(
      decryptAllWebCrypto(
        { file_key_b64: keyB64, file_salt_b64: saltB64, chunk_size_bytes: 65536 },
        ct
      )
    ).rejects.toThrow();
  });

  it("maps plaintext byte ranges to exact chunk-aligned ciphertext ranges", () => {
    const ctLen = ciphertextSizeForPlaintext(200_000, 65536);
    const plan = mapPlaintextRangeToCiphertext(70_000, 140_000, 65536, ctLen);
    expect(plan.firstChunk).toBe(1);
    expect(plan.lastChunk).toBe(2);
    expect(plan.leadingPlaintextOffset).toBe(70_000 - 65536);
    expect(plan.expectedPlaintextLen).toBe(70_000);
  });
});

describe("storage read lifetime", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it.each(["timeout", "close"])("aborts the storage connection before headers on %s", async (cause) => {
    const player = new AbortController();
    const read = fetchCiphertext({
      url: "file", length: 4, signal: player.signal,
      fetch: (_, init) => new Promise((_, reject) => {
        init?.signal?.addEventListener("abort", () => reject(new TypeError("Connection closed")));
      }),
    });
    const result = cause === "close"
      ? expect(read).rejects.toMatchObject({ name: "AbortError" })
      : expect(read).rejects.toBeInstanceOf(DirectS3TransportError);
    if (cause === "close") player.abort();
    await vi.advanceTimersByTimeAsync(10_000);
    await result;
    expect(await read.catch(isInterruptedS3Read)).toBe(cause === "timeout");
    expect(player.signal.aborted).toBe(cause === "close");
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each([true, false])("resets the idle timer on bytes, including a slow range (stalled: %s)", async (stall) => {
    let stream: ReadableStreamDefaultController<Uint8Array>;
    const read = fetchCiphertext({
      url: "file", start: 64, length: 2,
      fetch: async (_, init) => new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          stream = controller;
          init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Closed", "AbortError")));
        },
      }), { status: 206 }),
    });
    const result = stall
      ? expect(read).rejects.toBeInstanceOf(DirectS3TransportError)
      : expect(read).resolves.toEqual(Uint8Array.of(1, 2));
    await vi.advanceTimersByTimeAsync(8_000);
    stream!.enqueue(Uint8Array.of(1));
    await vi.advanceTimersByTimeAsync(8_000);
    if (stall) {
      await vi.advanceTimersByTimeAsync(2_000);
    } else {
      stream!.enqueue(Uint8Array.of(2));
      stream!.close();
    }
    await result;
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("reads of unknown length", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it.each(["headers", "body"])("gives up when a file goes silent before its %s", async (point) => {
    const reader = new AbortController();
    let connection: AbortSignal | null | undefined;
    const read = fetchBytes({
      url: "book", signal: reader.signal,
      fetch: (_, init) => {
        connection = init?.signal;
        if (point === "headers") {
          return new Promise((_, reject) => connection?.addEventListener("abort", () => reject(new TypeError("closed"))));
        }
        return Promise.resolve(new Response(new ReadableStream({
          start(controller) {
            controller.enqueue(Uint8Array.of(1));
            connection?.addEventListener("abort", () => controller.error(new TypeError("closed")));
          },
        })));
      },
    });
    const result = expect(read).rejects.toThrow("stopped responding");
    await vi.advanceTimersByTimeAsync(10_000);
    await result;
    expect(connection?.aborted).toBe(true);
    expect(reader.signal.aborted).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each(["arrives", "goes silent", "is left"])("waits out a cloud download until the file %s", async (end) => {
    const reader = new AbortController();
    let stream: ReadableStreamDefaultController<Uint8Array>;
    const read = fetchBytes({
      url: "book", signal: reader.signal, cloudDownload: true,
      fetch: async (_, init) => {
        // Through a relay even the headers wait for the download.
        await new Promise((resolve) => { setTimeout(resolve, 25_000); });
        return new Response(new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
            init?.signal?.addEventListener("abort", () => controller.error(new TypeError("closed")));
          },
        }));
      },
    });
    const result = end === "arrives" ? expect(read).resolves.toMatchObject({ data: Uint8Array.of(1) })
      : end === "goes silent" ? expect(read).rejects.toThrow("stopped responding")
        : expect(read).rejects.toMatchObject({ name: "AbortError" });
    await vi.advanceTimersByTimeAsync(300_000);
    if (end === "is left") reader.abort();
    else {
      stream!.enqueue(Uint8Array.of(1));
      if (end === "arrives") stream!.close();
      else await vi.advanceTimersByTimeAsync(10_000);
    }
    await result;
    expect(vi.getTimerCount()).toBe(0);
  });

  it("joins chunks, ignores an error page and leaves with the reader", async () => {
    const body = () => new ReadableStream<Uint8Array>({
      start(controller) { controller.enqueue(Uint8Array.of(1, 2)); controller.enqueue(Uint8Array.of(3)); controller.close(); },
    });
    const { data } = await fetchBytes({ url: "book", fetch: async () => new Response(body()) });
    expect([...data]).toEqual([1, 2, 3]);
    await expect(fetchBytes({ url: "book", fetch: async () => new Response("busy", { status: 503 }) })).rejects.toThrow("503");
    const reader = new AbortController();
    const read = fetchBytes({
      url: "book", signal: reader.signal,
      fetch: (_, init) => new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(new TypeError("closed")))),
    });
    reader.abort();
    await expect(read).rejects.toMatchObject({ name: "AbortError" });
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("storage response limits", () => {
  it("cancels an ignored range or oversized response without reading to EOF", async () => {
    for (const status of [200, 206]) {
      let cancelled = false;
      const body = new ReadableStream({
        start(controller) { controller.enqueue(new Uint8Array(80)); },
        cancel() { cancelled = true; },
      });
      const read = fetchCiphertext({
        url: "https://storage.example/file", start: 64, length: 79,
        fetch: async () => new Response(body, { status }),
      });
      if (status === 200) await expect(read).rejects.toBeInstanceOf(DirectS3TransportError);
      else await expect(read).rejects.toThrow("more data");
      expect(cancelled).toBe(true);
    }
  });

  it.each([200, 400, 401, 403, 404, 408, 416, 429, 500, 502, 503, 504])(
    "only retries temporary storage responses (HTTP %i)", async (status) => {
      const read = (headers: HeadersInit) => fetchCiphertext({
        url: "file", start: 64, length: 80,
        fetch: async () => new Response(null, { status, headers }),
      }).catch(isInterruptedS3Read);
      expect(await read({})).toBe([408, 500, 502, 503, 504].includes(status));
      expect(await read({ "Retry-After": "60" })).toBe(false);
    }
  );

  it("does not treat a short read or HTTP denial as a CORS failure", async () => {
    for (const status of [206, 403]) {
      const read = fetchCiphertext({
        url: "https://storage.example/file", start: 64, length: 80,
        fetch: async () => new Response(new Uint8Array(79), { status }),
      });
      await expect(read).rejects.toThrow(status === 206 ? "incomplete" : "403");
      await expect(read).rejects.not.toBeInstanceOf(DirectS3TransportError);
      expect(await read.catch(isInterruptedS3Read)).toBe(status === 206);
    }
  });
});
