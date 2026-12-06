/**
 * How Prism's Cast receiver picks what to play for a LOAD: the sender loads a cast link's worker
 * stream URL; when that link is `direct`, the receiver swaps it for the file straight from S3,
 * decrypting PrismCrypt on the device. Anything that fails falls back to the worker URL, with the
 * real error kept for the sender.
 */
import type { S3DecryptionParamsDto } from "@prism/api-client";

/** Custom message namespace between Prism senders and the receiver. */
export const PRISM_CAST_NAMESPACE = "urn:x-cast:art.arcane.prism";

export type ReceiverMode = "direct-encrypted" | "direct" | "worker";

export interface CastDirect {
  url: string;
  content_type: string;
  decryption: S3DecryptionParamsDto | null;
  expires_at: string;
}

export interface ResolvedSource {
  url: string;
  mode: ReceiverMode;
  /** Why it fell back to the worker, when it did. */
  note: string | null;
}

/** A status the receiver sends the sender over `PRISM_CAST_NAMESPACE`. */
export interface ReceiverStatusMessage {
  type: "status";
  mode: ReceiverMode | "error";
  note: string | null;
}

const TOKEN_PATH = /\/api\/v1\/cast\/(stream|hls)\/([A-Za-z0-9_-]+)/;

/** The token of a worker cast URL and whether it is a direct stream (not HLS). */
export function castTokenFromUrl(url: string): { token: string; stream: boolean } | null {
  const m = url.match(TOKEN_PATH);
  if (!m) return null;
  return { token: m[2]!, stream: m[1] === "stream" };
}

export interface ResolveDeps {
  fetch: typeof fetch;
  /** Streams an encrypted file through the receiver's service worker; returns its local URL. */
  serviceWorkerUrl?: (direct: CastDirect) => Promise<string>;
  /** Downloads and decrypts the whole file into a blob: URL. */
  blobUrl?: (direct: CastDirect) => Promise<string>;
}

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export async function resolveCastSource(contentUrl: string, deps: ResolveDeps): Promise<ResolvedSource> {
  const worker = (note: string | null): ResolvedSource => ({ url: contentUrl, mode: "worker", note });
  const parsed = castTokenFromUrl(contentUrl);
  if (!parsed || !parsed.stream) return worker(null);

  let direct: CastDirect;
  try {
    const origin = new URL(contentUrl).origin;
    const res = await deps.fetch(`${origin}/api/v1/cast/direct/${parsed.token}`);
    if (res.status === 404) return worker(null);
    if (!res.ok) {
      const body = await res.text().catch(() => "");
      return worker(`Direct S3 refused (${res.status})${body ? `: ${body}` : ""}`);
    }
    direct = (await res.json()) as CastDirect;
  } catch (err) {
    return worker(`Direct S3 lookup failed: ${message(err)}`);
  }

  if (!direct.decryption) return { url: direct.url, mode: "direct", note: null };

  const errors: string[] = [];
  for (const attempt of [deps.serviceWorkerUrl, deps.blobUrl]) {
    if (!attempt) continue;
    try {
      return { url: await attempt(direct), mode: "direct-encrypted", note: null };
    } catch (err) {
      errors.push(message(err));
    }
  }
  return worker(errors.length ? `Couldn't decrypt on the receiver: ${errors.join("; ")}` : null);
}

/** URL-safe base64 of a JSON value, for the service worker's stateless media URLs. */
export function encodeDescriptor(value: unknown): string {
  const bytes = new TextEncoder().encode(JSON.stringify(value));
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function decodeDescriptor<T>(encoded: string): T {
  const b64 = encoded.replace(/-/g, "+").replace(/_/g, "/");
  const bin = atob(b64 + "=".repeat((4 - (b64.length % 4)) % 4));
  const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
  return JSON.parse(new TextDecoder().decode(bytes)) as T;
}

/** Path the receiver's service worker answers: `/cast-receiver/media/<id>?d=<descriptor>`. */
export const MEDIA_PATH = /^\/cast-receiver\/media\/([A-Za-z0-9_-]+)$/;

export function mediaUrl(direct: CastDirect): string {
  const id = direct.decryption?.source_object_id ?? "file";
  return `/cast-receiver/media/${id}?d=${encodeDescriptor(direct)}`;
}
