/**
 * Answers HTTP range requests from a plaintext range reader (for example an
 * `EncryptedS3RangeReader`), so a `<video>` element can stream a file that is decrypted chunk by
 * chunk in a service worker. Used by Prism's Cast receiver.
 */

export interface PlaintextRangeReader {
  readonly plaintextLength: number;
  readRange(begin: number, end: number): Promise<Uint8Array>;
}

export interface RangeReply {
  status: number;
  headers: Record<string, string>;
  body: Uint8Array;
}

/** The largest slice answered for an open-ended `bytes=N-` request; the player asks again. */
export const DEFAULT_MAX_RANGE_SPAN = 2 * 1024 * 1024;

/**
 * Parses a single `Range: bytes=...` header against `size`. Returns `[start, endExclusive]`,
 * `null` when there is no usable range header (serve everything), or `"unsatisfiable"`.
 */
export function parseByteRange(
  header: string | null | undefined,
  size: number,
  maxSpan = DEFAULT_MAX_RANGE_SPAN,
): [number, number] | null | "unsatisfiable" {
  const m = header?.trim().match(/^bytes=(\d*)-(\d*)$/i);
  if (!m) return null;
  const [, a, b] = m;
  if (!a && !b) return null;
  if (!a) {
    const n = Number(b);
    if (n === 0) return "unsatisfiable";
    return [Math.max(0, size - n), size];
  }
  const start = Number(a);
  if (start >= size) return "unsatisfiable";
  const end = b ? Math.min(Number(b) + 1, size) : Math.min(start + maxSpan, size);
  if (end <= start) return "unsatisfiable";
  return [start, end];
}

export function describeMediaRange(
  size: number,
  rangeHeader: string | null | undefined,
  contentType: string,
  maxSpan = DEFAULT_MAX_RANGE_SPAN,
): { status: number; headers: Record<string, string>; start: number; end: number } {
  const range = parseByteRange(rangeHeader, size, maxSpan);
  const base = { "Content-Type": contentType, "Accept-Ranges": "bytes", "Cache-Control": "no-store" };
  if (range === "unsatisfiable") {
    return { status: 416, headers: { ...base, "Content-Range": `bytes */${size}` }, start: 0, end: 0 };
  }
  const [start, end] = range ?? [0, size];
  return {
    start, end, status: range ? 206 : 200,
    headers: {
      ...base,
      "Content-Length": String(end - start),
      ...(range ? { "Content-Range": `bytes ${start}-${end - 1}/${size}` } : {}),
    },
  };
}

export async function serveDecryptedRange(
  reader: PlaintextRangeReader,
  rangeHeader: string | null | undefined,
  contentType: string,
  maxSpan = DEFAULT_MAX_RANGE_SPAN,
): Promise<RangeReply> {
  const { status, headers, start, end } = describeMediaRange(reader.plaintextLength, rangeHeader, contentType, maxSpan);
  const body = start === end ? new Uint8Array(0) : await reader.readRange(start, end);
  return { status, headers, body };
}
