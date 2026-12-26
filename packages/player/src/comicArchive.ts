import { inflateSync } from "fflate";
import { fetchBytes, withIdleLimit } from "./prismcrypt";
import type { EncryptedS3RangeReader } from "./readerTransport";

/** Anything that can read a byte range of a file: a worker stream or a direct encrypted S3 object. */
export interface RangeSource {
  readonly length: number;
  readRange(begin: number, end: number, signal?: AbortSignal): Promise<Uint8Array>;
}

/** HTTP Range reads against a worker stream URL (`Authorization` added by the caller). */
export class HttpRangeSource implements RangeSource {
  fetchedBytesTotal = 0;
  constructor(
    public readonly url: string,
    public readonly length: number,
    private readonly headers: Record<string, string> = {},
    private readonly fetchImpl: typeof fetch = (i, init) => globalThis.fetch(i, init)
  ) {}

  async readRange(begin: number, end: number, signal?: AbortSignal): Promise<Uint8Array> {
    if (end <= begin) return new Uint8Array(0);
    const { response, data } = await fetchBytes({
      fetch: this.fetchImpl, url: this.url, signal,
      headers: { ...this.headers, Range: `bytes=${begin}-${end - 1}` },
    });
    this.fetchedBytesTotal += data.length;
    // A server that ignores Range sends the whole file.
    const range = response.status === 200 && data.length > end - begin ? data.slice(begin, end) : data;
    if (range.length !== end - begin) throw new Error("The file ended early.");
    return range;
  }
}

/** A direct encrypted S3 object, decrypted chunk by chunk in the browser (0 worker bytes). */
export function encryptedRangeSource(reader: EncryptedS3RangeReader): RangeSource {
  return { length: reader.plaintextLength, readRange: (b, e, signal) => reader.readRange(b, e, signal) };
}

/** Another origin can hide `Content-Range` from the page, but not the length of a plain answer. */
function wholeLength(url: string, headers: Record<string, string>, fetchImpl: typeof fetch, signal?: AbortSignal) {
  return withIdleLimit(signal, async (limited) => {
    const response = await fetchImpl(url, { headers, signal: limited });
    await response.body?.cancel();
    return response.ok ? Number(response.headers.get("Content-Length")) : 0;
  });
}

/**
 * A file whose size is unknown until the first ranged read answers with `Content-Range`. That
 * read also waits for a `cloudDownload`, so later ones find the file on the worker's disk.
 */
export async function httpRangeSource(
  url: string,
  headers: Record<string, string> = {},
  fetchImpl: typeof fetch = (i, init) => globalThis.fetch(i, init),
  signal?: AbortSignal,
  cloudDownload?: boolean,
): Promise<HttpRangeSource> {
  const { response, data } = await fetchBytes({
    fetch: fetchImpl, url, signal, cloudDownload, headers: { ...headers, Range: "bytes=0-0" },
  });
  const stated = Number(response.headers.get("Content-Range")?.split("/")[1]);
  // A server that ignores Range sends the whole file.
  const total = response.status === 200 ? data.length : stated || await wholeLength(url, headers, fetchImpl, signal);
  if (!Number.isFinite(total) || total <= 0) throw new Error("The server didn't report the file's size");
  return new HttpRangeSource(url, total, headers, fetchImpl);
}

export interface ZipEntry {
  name: string;
  method: number;
  compressedSize: number;
  size: number;
  localHeaderOffset: number;
}

const EOCD_SIG = 0x06054b50;
const ZIP64_EOCD_LOCATOR_SIG = 0x07064b50;
const ZIP64_EOCD_SIG = 0x06064b50;
const CDIR_SIG = 0x02014b50;
const LOCAL_SIG = 0x04034b50;

// Callers bounds-check `o` before reading; `?? 0` only satisfies noUncheckedIndexedAccess.
function u16(b: Uint8Array, o: number) {
  return (b[o] ?? 0) | ((b[o + 1] ?? 0) << 8);
}
function u32(b: Uint8Array, o: number) {
  return ((b[o] ?? 0) | ((b[o + 1] ?? 0) << 8) | ((b[o + 2] ?? 0) << 16) | ((b[o + 3] ?? 0) << 24)) >>> 0;
}
function u64(b: Uint8Array, o: number) {
  return u32(b, o) + u32(b, o + 4) * 2 ** 32;
}

/**
 * Reads a zip's central directory with two or three range reads (the tail, then the directory),
 * so a comic opens without downloading the whole archive. Supports stored and deflated entries
 * and zip64 sizes.
 */
export async function readZipDirectory(src: RangeSource): Promise<ZipEntry[]> {
  const tailLen = Math.min(src.length, 65_557);
  const tail = await src.readRange(src.length - tailLen, src.length);
  let eocd = -1;
  for (let i = tail.length - 22; i >= 0; i--) {
    if (u32(tail, i) === EOCD_SIG) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("Not a zip archive (no end of central directory)");
  let count = u16(tail, eocd + 10);
  let dirSize = u32(tail, eocd + 12);
  let dirOffset = u32(tail, eocd + 16);
  const locator = eocd - 20;
  if (locator >= 0 && u32(tail, locator) === ZIP64_EOCD_LOCATOR_SIG) {
    const z64Offset = u64(tail, locator + 8);
    const z64 = await src.readRange(z64Offset, z64Offset + 56);
    if (u32(z64, 0) === ZIP64_EOCD_SIG) {
      count = u64(z64, 32);
      dirSize = u64(z64, 40);
      dirOffset = u64(z64, 48);
    }
  }
  const dir = await src.readRange(dirOffset, dirOffset + dirSize);
  const decoder = new TextDecoder();
  const entries: ZipEntry[] = [];
  let p = 0;
  for (let n = 0; n < count && p + 46 <= dir.length; n++) {
    if (u32(dir, p) !== CDIR_SIG) throw new Error("Corrupt zip central directory");
    const method = u16(dir, p + 10);
    let compressedSize = u32(dir, p + 20);
    let size = u32(dir, p + 24);
    const nameLen = u16(dir, p + 28);
    const extraLen = u16(dir, p + 30);
    const commentLen = u16(dir, p + 32);
    let localHeaderOffset = u32(dir, p + 42);
    const name = decoder.decode(dir.subarray(p + 46, p + 46 + nameLen));
    // zip64 extended information (0x0001) holds whichever fields were 0xFFFFFFFF.
    let e = p + 46 + nameLen;
    const extraEnd = e + extraLen;
    while (e + 4 <= extraEnd) {
      const id = u16(dir, e);
      const len = u16(dir, e + 2);
      if (id === 0x0001) {
        let q = e + 4;
        if (size === 0xffffffff) {
          size = u64(dir, q);
          q += 8;
        }
        if (compressedSize === 0xffffffff) {
          compressedSize = u64(dir, q);
          q += 8;
        }
        if (localHeaderOffset === 0xffffffff) localHeaderOffset = u64(dir, q);
      }
      e += 4 + len;
    }
    if (!name.endsWith("/")) entries.push({ name, method, compressedSize, size, localHeaderOffset });
    p = extraEnd + commentLen;
  }
  return entries;
}

/** One entry's bytes: the local header (for its variable-length fields), then the data. */
export async function readZipEntry(src: RangeSource, entry: ZipEntry): Promise<Uint8Array> {
  const head = await src.readRange(entry.localHeaderOffset, entry.localHeaderOffset + 30);
  if (u32(head, 0) !== LOCAL_SIG) throw new Error(`Corrupt zip entry ${entry.name}`);
  const start = entry.localHeaderOffset + 30 + u16(head, 26) + u16(head, 28);
  const data = await src.readRange(start, start + entry.compressedSize);
  if (entry.method === 0) return data;
  if (entry.method === 8) return inflateSync(data, { out: new Uint8Array(entry.size) });
  throw new Error(`Unsupported zip compression method ${entry.method} in ${entry.name}`);
}

/** The same order the worker stores: digit runs as numbers, the rest case-insensitive. */
export function naturalCompare(a: string, b: string): number {
  const ra = /(\d+)|(\D+)/g;
  const pa = a.match(ra) ?? [];
  const pb = b.match(ra) ?? [];
  for (let i = 0; i < Math.min(pa.length, pb.length); i++) {
    const x = pa[i]!;
    const y = pb[i]!;
    const dx = /^\d/.test(x);
    const dy = /^\d/.test(y);
    if (dx && dy) {
      const tx = x.replace(/^0+/, "");
      const ty = y.replace(/^0+/, "");
      if (tx.length !== ty.length) return tx.length - ty.length;
      if (tx !== ty) return tx < ty ? -1 : 1;
    } else {
      const lx = x.toLowerCase();
      const ly = y.toLowerCase();
      if (lx !== ly) return lx < ly ? -1 : 1;
    }
  }
  if (pa.length !== pb.length) return pa.length - pb.length;
  return a < b ? -1 : a > b ? 1 : 0;
}

const PAGE_RE = /\.(jpe?g|png|webp|gif|avif|bmp)$/i;

export function isComicPage(name: string): boolean {
  const lower = name.toLowerCase();
  if (lower.startsWith("__macosx/") || lower.includes("/__macosx/")) return false;
  const base = lower.split("/").pop() ?? lower;
  return !base.startsWith(".") && PAGE_RE.test(base);
}

export function pageMime(name: string): string {
  const ext = name.split(".").pop()?.toLowerCase();
  if (ext === "png") return "image/png";
  if (ext === "webp") return "image/webp";
  if (ext === "gif") return "image/gif";
  if (ext === "avif") return "image/avif";
  if (ext === "bmp") return "image/bmp";
  return "image/jpeg";
}

/** A CBZ read page by page over ranged reads, with a small cache of decoded pages. */
export class ZipComic {
  private constructor(
    private readonly src: RangeSource,
    readonly pages: ZipEntry[]
  ) {}
  private readonly cache = new Map<number, Promise<Blob>>();

  static async open(src: RangeSource, order?: string[]): Promise<ZipComic> {
    const entries = await readZipDirectory(src);
    const byName = new Map(entries.map((e) => [e.name, e]));
    const pages = order?.length
      ? order.map((n) => byName.get(n)).filter((e): e is ZipEntry => !!e)
      : entries.filter((e) => isComicPage(e.name)).sort((a, b) => naturalCompare(a.name, b.name));
    return new ZipComic(src, pages);
  }

  page(index: number): Promise<Blob> {
    let p = this.cache.get(index);
    if (!p) {
      const entry = this.pages[index];
      if (!entry) return Promise.reject(new Error(`No page ${index + 1}`));
      p = readZipEntry(this.src, entry).then(
        (bytes) => new Blob([bytes as Uint8Array<ArrayBuffer>], { type: pageMime(entry.name) })
      );
      p.catch(() => this.cache.delete(index));
      this.cache.set(index, p);
      if (this.cache.size > 24) {
        const oldest = this.cache.keys().next().value;
        if (oldest !== undefined && oldest !== index) this.cache.delete(oldest);
      }
    }
    return p;
  }
}
