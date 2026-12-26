import type { S3DecryptionParamsDto } from "@prism/api-client";

export const PRISM_CRYPT_MAGIC = new Uint8Array([
  0x50, 0x52, 0x53, 0x4d, 0x45, 0x4e, 0x43, 0x31, // "PRSMENC1"
]);
export const PRISM_CRYPT_VERSION = 0x01;
export const PRISM_CRYPT_CIPHER_AES256GCM = 0x01;
export const PRISM_CRYPT_HEADER_LEN = 64;
export const PRISM_CRYPT_TAG_LEN = 16;
export const PRISM_CRYPT_DEFAULT_CHUNK_SIZE = 65536;
const NONCE_DOMAIN = new TextEncoder().encode("prismcrypt-v1-nonce");

export interface CiphertextRange {
  firstChunk: number;
  lastChunk: number;
  totalChunks: number;
  ciphertextStart: number;
  ciphertextEnd: number;
  leadingPlaintextOffset: number;
  expectedPlaintextLen: number;
}

export function base64ToBytes(b64: string): Uint8Array<ArrayBuffer> {
  const bin = atob(b64);
  const out = new Uint8Array(new ArrayBuffer(bin.length));
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]!);
  }
  return btoa(bin);
}

function u64LeBytes(value: number): Uint8Array {
  const buf = new ArrayBuffer(8);
  const view = new DataView(buf);
  view.setBigUint64(0, BigInt(value), true);
  return new Uint8Array(buf);
}

export function ciphertextSizeForPlaintext(
  plaintextSize: number,
  chunkSize: number
): number {
  if (plaintextSize === 0) {
    return PRISM_CRYPT_HEADER_LEN + PRISM_CRYPT_TAG_LEN;
  }
  const chunks = Math.ceil(plaintextSize / chunkSize);
  return PRISM_CRYPT_HEADER_LEN + plaintextSize + chunks * PRISM_CRYPT_TAG_LEN;
}

export function plaintextSizeForCiphertext(
  ciphertextSize: number,
  chunkSize: number
): number {
  if (ciphertextSize < PRISM_CRYPT_HEADER_LEN + PRISM_CRYPT_TAG_LEN) {
    throw new Error("PrismCrypt ciphertext too short");
  }
  const body = ciphertextSize - PRISM_CRYPT_HEADER_LEN;
  const stride = chunkSize + PRISM_CRYPT_TAG_LEN;
  const chunks = Math.ceil(body / stride);
  return body - chunks * PRISM_CRYPT_TAG_LEN;
}

export function mapPlaintextRangeToCiphertext(
  start: number,
  end: number,
  chunkPlaintextSize: number,
  ciphertextSize: number
): CiphertextRange {
  const stride = chunkPlaintextSize + PRISM_CRYPT_TAG_LEN;
  const body = ciphertextSize - PRISM_CRYPT_HEADER_LEN;
  const totalChunks = Math.ceil(body / stride);
  if (start === end) {
    return {
      firstChunk: 0,
      lastChunk: 0,
      totalChunks,
      ciphertextStart: PRISM_CRYPT_HEADER_LEN,
      ciphertextEnd: PRISM_CRYPT_HEADER_LEN,
      leadingPlaintextOffset: 0,
      expectedPlaintextLen: 0,
    };
  }
  const firstChunk = Math.floor(start / chunkPlaintextSize);
  const lastChunk = Math.floor((end - 1) / chunkPlaintextSize);
  const ciphertextStart = PRISM_CRYPT_HEADER_LEN + firstChunk * stride;
  const ciphertextEnd = Math.min(
    ciphertextSize,
    PRISM_CRYPT_HEADER_LEN + (lastChunk + 1) * stride
  );
  return {
    firstChunk,
    lastChunk,
    totalChunks,
    ciphertextStart,
    ciphertextEnd,
    leadingPlaintextOffset: start - firstChunk * chunkPlaintextSize,
    expectedPlaintextLen: end - start,
  };
}

async function deriveChunkNonce(
  fileSalt: Uint8Array,
  chunkIndex: number
): Promise<Uint8Array<ArrayBuffer>> {
  const input = new Uint8Array(NONCE_DOMAIN.length + fileSalt.length + 8);
  input.set(NONCE_DOMAIN, 0);
  input.set(fileSalt, NONCE_DOMAIN.length);
  input.set(u64LeBytes(chunkIndex), NONCE_DOMAIN.length + fileSalt.length);
  const digest = await crypto.subtle.digest("SHA-256", input);
  return new Uint8Array(digest.slice(0, 12));
}

function buildChunkAad(
  headerRaw: Uint8Array,
  chunkIndex: number,
  isFinal: boolean
): Uint8Array<ArrayBuffer> {
  const aad = new Uint8Array(new ArrayBuffer(PRISM_CRYPT_HEADER_LEN + 9));
  aad.set(headerRaw, 0);
  aad.set(u64LeBytes(chunkIndex), PRISM_CRYPT_HEADER_LEN);
  aad[PRISM_CRYPT_HEADER_LEN + 8] = isFinal ? 1 : 0;
  return aad;
}

async function computeHeaderMac(
  fileKeyBytes: Uint8Array<ArrayBuffer>,
  headerPrefix48: Uint8Array<ArrayBuffer>
): Promise<Uint8Array> {
  const hmacKey = await crypto.subtle.importKey(
    "raw",
    fileKeyBytes,
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"]
  );
  const sig = await crypto.subtle.sign("HMAC", hmacKey, headerPrefix48);
  return new Uint8Array(sig, 0, 16);
}

export async function buildPrismCryptHeader(
  fileKeyBytes: Uint8Array<ArrayBuffer>,
  fileSalt: Uint8Array,
  chunkSize: number
): Promise<Uint8Array<ArrayBuffer>> {
  const header = new Uint8Array(new ArrayBuffer(PRISM_CRYPT_HEADER_LEN));
  header.set(PRISM_CRYPT_MAGIC, 0);
  header[8] = PRISM_CRYPT_VERSION;
  header[9] = PRISM_CRYPT_CIPHER_AES256GCM;
  const view = new DataView(header.buffer);
  view.setUint32(10, chunkSize, true);
  view.setUint16(14, 0, true);
  header.set(fileSalt, 16);
  const prefix48 = new Uint8Array(header.buffer.slice(0, 48));
  const mac = await computeHeaderMac(fileKeyBytes, prefix48);
  header.set(mac, 48);
  return header;
}

export async function verifyPrismCryptHeader(
  header: Uint8Array,
  fileKeyBytes: Uint8Array<ArrayBuffer>
): Promise<{ chunkSize: number; fileSalt: Uint8Array }> {
  if (header.length !== PRISM_CRYPT_HEADER_LEN) {
    throw new Error("Invalid PrismCrypt header length");
  }
  for (let i = 0; i < 8; i++) {
    if (header[i] !== PRISM_CRYPT_MAGIC[i]) {
      throw new Error("Invalid PrismCrypt magic");
    }
  }
  if (header[8] !== PRISM_CRYPT_VERSION) {
    throw new Error(`Unsupported PrismCrypt version: ${header[8]}`);
  }
  const view = new DataView(header.buffer, header.byteOffset, header.byteLength);
  const chunkSize = view.getUint32(10, true);
  const fileSalt = header.slice(16, 48);
  const prefix48 = new Uint8Array(header.slice(0, 48).buffer);
  const expectedMac = await computeHeaderMac(fileKeyBytes, prefix48);
  for (let i = 0; i < 16; i++) {
    if (header[48 + i] !== expectedMac[i]) {
      throw new Error("PrismCrypt header MAC verification failed");
    }
  }
  return { chunkSize, fileSalt };
}

type EncryptionParams = Pick<S3DecryptionParamsDto, "file_key_b64" | "file_salt_b64" | "chunk_size_bytes">;

async function* encryptedBlocks(params: EncryptionParams, plaintext: Blob | Uint8Array) {
  const chunkSize = params.chunk_size_bytes;
  if (!Number.isSafeInteger(chunkSize) || chunkSize < 1) throw new Error("Invalid encryption chunk size");
  const keyBytes = base64ToBytes(params.file_key_b64);
  const saltBytes = base64ToBytes(params.file_salt_b64);
  const aesKey = await crypto.subtle.importKey(
    "raw",
    keyBytes,
    { name: "AES-GCM" },
    false,
    ["encrypt"]
  );
  const header = await buildPrismCryptHeader(keyBytes, saltBytes, chunkSize);
  yield header;
  const length = plaintext instanceof Blob ? plaintext.size : plaintext.byteLength;
  const totalChunks = Math.max(1, Math.ceil(length / chunkSize));
  const chunksPerRead = Math.max(1, Math.floor(1024 * 1024 / chunkSize));
  for (let first = 0; first < totalChunks; first += chunksPerRead) {
    const limit = Math.min(totalChunks, first + chunksPerRead);
    const start = first * chunkSize;
    const end = Math.min(length, limit * chunkSize);
    const slice = plaintext.slice(start, end);
    const block = slice instanceof Blob ? new Uint8Array(await slice.arrayBuffer()) : slice;
    if (block.byteLength !== end - start) throw new Error("Incomplete upload file read");
    for (let index = first; index < limit; index++) {
      const offset = (index - first) * chunkSize;
      const nonce = await deriveChunkNonce(saltBytes, index);
      const aad = buildChunkAad(header, index, index + 1 === totalChunks);
      yield new Uint8Array(await crypto.subtle.encrypt(
        { name: "AES-GCM", iv: nonce, additionalData: aad },
        aesKey,
        block.subarray(offset, offset + chunkSize)
      ));
    }
  }
}

export async function* encryptFilePartsWebCrypto(file: Blob, params: EncryptionParams, partSize: number) {
  if (!Number.isSafeInteger(partSize) || partSize < 1) throw new Error("Invalid upload part size");
  let pieces: BlobPart[] = [];
  let buffered = 0;
  for await (const block of encryptedBlocks(params, file)) {
    let offset = 0;
    while (offset < block.length) {
      const size = Math.min(partSize - buffered, block.length - offset);
      pieces.push(block.subarray(offset, offset + size));
      buffered += size;
      offset += size;
      if (buffered === partSize) {
        const part = new Blob(pieces);
        pieces = [];
        buffered = 0;
        yield part;
      }
    }
  }
  if (buffered) yield new Blob(pieces);
}

export async function encryptAllWebCrypto(
  fileKeyB64: string,
  fileSaltB64: string,
  chunkSize: number,
  plaintext: Uint8Array
): Promise<Uint8Array<ArrayBuffer>> {
  const params = { file_key_b64: fileKeyB64, file_salt_b64: fileSaltB64, chunk_size_bytes: chunkSize };
  const out = new Uint8Array(ciphertextSizeForPlaintext(plaintext.length, chunkSize));
  let offset = 0;
  for await (const block of encryptedBlocks(params, plaintext)) {
    out.set(block, offset);
    offset += block.length;
  }
  return out;
}

/**
 * Decrypts a complete PrismCrypt v1 ciphertext buffer using WebCrypto AES-256-GCM.
 */
export async function decryptAllWebCrypto(
  params: EncryptionParams,
  ciphertext: Uint8Array
): Promise<Uint8Array<ArrayBuffer>> {
  const keyBytes = base64ToBytes(params.file_key_b64);
  const header = ciphertext.slice(0, PRISM_CRYPT_HEADER_LEN);
  const { chunkSize, fileSalt } = await verifyPrismCryptHeader(header, keyBytes);
  const aesKey = await crypto.subtle.importKey(
    "raw",
    keyBytes,
    { name: "AES-GCM" },
    false,
    ["decrypt"]
  );

  const plaintextLen = plaintextSizeForCiphertext(ciphertext.length, chunkSize);
  const out = new Uint8Array(new ArrayBuffer(plaintextLen));
  const stride = chunkSize + PRISM_CRYPT_TAG_LEN;
  const totalChunks = Math.ceil(
    (ciphertext.length - PRISM_CRYPT_HEADER_LEN) / stride
  );

  let readPos = PRISM_CRYPT_HEADER_LEN;
  let writePos = 0;
  for (let idx = 0; idx < totalChunks; idx++) {
    const isFinal = idx + 1 === totalChunks;
    const remaining = ciphertext.length - readPos;
    const ctLen = isFinal ? remaining : Math.min(stride, remaining);
    const ctChunk = ciphertext.slice(readPos, readPos + ctLen);
    const nonce = await deriveChunkNonce(fileSalt, idx);
    const aad = buildChunkAad(header, idx, isFinal);
    const pt = new Uint8Array(
      await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: nonce, additionalData: aad },
        aesKey,
        ctChunk
      )
    );
    out.set(pt, writePos);
    readPos += ctLen;
    writePos += pt.length;
  }
  return out;
}

export class DirectS3TransportError extends Error {}

// A lost connection can use the authorized worker fallback on open. An
// HTTP error or short body must stay on the direct path even if transient.
class InterruptedConnection extends DirectS3TransportError {}
class InterruptedResponse extends Error {}

export function isInterruptedS3Read(error: unknown): boolean {
  return error instanceof InterruptedConnection || error instanceof InterruptedResponse;
}

export const STORAGE_IDLE_MS = 10_000;

/**
 * Runs one storage read. Bounds silence before headers and between chunks, including the final
 * EOF. Only cancels this read, so the player can still request an authorized fallback.
 * With `untilFirst`, the silence before the first progress has no limit.
 */
export async function withIdleLimit<T>(
  signal: AbortSignal | undefined,
  read: (signal: AbortSignal, progress: () => void) => Promise<T>,
  untilFirst = false,
): Promise<T> {
  signal?.throwIfAborted();
  const request = new AbortController();
  const cancel = () => request.abort(signal?.reason);
  signal?.addEventListener("abort", cancel, { once: true });
  const stalled = () => request.abort(new InterruptedConnection("Storage stopped responding."));
  let timer = untilFirst ? undefined : setTimeout(stalled, STORAGE_IDLE_MS);
  const progress = () => {
    clearTimeout(timer);
    timer = setTimeout(stalled, STORAGE_IDLE_MS);
  };
  try {
    return await read(request.signal, progress);
  } catch (error) {
    signal?.throwIfAborted();
    request.signal.throwIfAborted();
    if (error instanceof TypeError) {
      throw new InterruptedConnection("The browser couldn't reach the storage server.");
    }
    throw error;
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", cancel);
  }
}

export async function fetchCiphertext(options: {
  fetch: typeof fetch;
  url: string;
  start?: number;
  length: number;
  signal?: AbortSignal;
}): Promise<Uint8Array<ArrayBuffer>> {
  const { fetch, url, start, length } = options;
  const headers = start === undefined ? undefined : { Range: `bytes=${start}-${start + length - 1}` };
  return withIdleLimit(options.signal, async (signal, progress) => {
    const response = await fetch(url, { headers, signal, cache: "no-store" });
    signal.throwIfAborted();
    if (response.status !== (headers ? 206 : 200) || !response.body) {
      await response.body?.cancel();
      if (headers && response.status === 200) throw new DirectS3TransportError("Storage ignored the requested range.");
      const message = `Direct S3 fetch failed (${response.status})`;
      if ([408, 500, 502, 503, 504].includes(response.status) && !response.headers.has("Retry-After")) {
        throw new InterruptedResponse(message);
      }
      throw new Error(message);
    }
    progress();
    const reader = response.body.getReader();
    const data = new Uint8Array(length);
    let offset = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        signal.throwIfAborted();
        if (done) break;
        if (value.length > length - offset) {
          await reader.cancel();
          throw new Error("Storage returned more data than requested.");
        }
        data.set(value, offset);
        offset += value.length;
        if (value.length) progress();
      }
    } finally {
      reader.releaseLock();
    }
    if (offset !== length) throw new InterruptedResponse("Storage returned an incomplete response.");
    return data;
  });
}

/**
 * Reads a whole response of any length under the same limit on silence. A `cloudDownload` sends
 * nothing until the worker has the file, so its limit starts with the first bytes.
 */
export async function fetchBytes(options: {
  fetch: typeof fetch;
  url: string;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  cloudDownload?: boolean;
}): Promise<{ response: Response; data: Uint8Array<ArrayBuffer> }> {
  const { fetch, url, headers, cloudDownload } = options;
  return withIdleLimit(options.signal, async (signal, progress) => {
    const response = await fetch(url, { headers, signal });
    signal.throwIfAborted();
    if (!response.ok) {
      await response.body?.cancel();
      throw new Error(`File read failed (${response.status})`);
    }
    if (!cloudDownload) progress();
    const chunks: Uint8Array[] = [];
    let size = 0;
    const reader = response.body?.getReader();
    while (reader) {
      const { done, value } = await reader.read();
      signal.throwIfAborted();
      if (done) break;
      chunks.push(value);
      size += value.length;
      if (value.length) progress();
    }
    const data = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) {
      data.set(chunk, offset);
      offset += chunk.length;
    }
    return { response, data };
  }, cloudDownload);
}

export function reportDecryptionError(error: unknown): never {
  if (error instanceof DOMException && error.name === "OperationError") {
    throw new Error("Couldn't verify the encrypted media. Check the file and its key.");
  }
  throw error;
}

export async function fetchAndDecryptDirectS3ToBlobUrl(
  presignedUrl: string,
  params: S3DecryptionParamsDto,
  mimeType = "video/mp4",
  signal?: AbortSignal
): Promise<string> {
  const ciphertext = await fetchCiphertext({ fetch, url: presignedUrl, length: params.ciphertext_size_bytes, signal });
  signal?.throwIfAborted();
  const plain = await decryptAllWebCrypto(params, ciphertext).catch(reportDecryptionError);
  signal?.throwIfAborted();
  const blob = new Blob([plain], { type: mimeType });
  return URL.createObjectURL(blob);
}
