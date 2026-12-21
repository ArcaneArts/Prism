import type { CastDirectResponse, S3DecryptionParamsDto } from "@prism/api-client";
import { ciphertextSizeForPlaintext, DirectS3TransportError } from "@prism/player";
import { MAX_MEDIA_BLOB_BYTES } from "../lib/browserMedia";

export const PRISM_CAST_NAMESPACE = "urn:x-cast:art.arcane.prism";

export type ReceiverMode = "direct-encrypted" | "direct" | "worker";
type EncryptedCast = CastDirectResponse & { decryption: S3DecryptionParamsDto };

export interface ResolvedSource {
  url: string;
  mode: ReceiverMode;
  note: string | null;
}

export interface ReceiverStatusMessage {
  type: "status";
  mode: ReceiverMode | "error";
  note: string | null;
}

export function castTokenFromUrl(url: string): { token: string; stream: boolean } | null {
  const match = url.match(/\/api\/v1\/cast\/(stream|hls)\/([A-Za-z0-9_-]+)/);
  if (!match?.[2]) return null;
  return { token: match[2], stream: match[1] === "stream" };
}

export interface ResolveDeps {
  fetch: typeof fetch;
  serviceWorkerUrl: (direct: EncryptedCast, signal: AbortSignal) => Promise<string>;
  blobUrl: (direct: EncryptedCast, signal: AbortSignal) => Promise<string>;
}

function isDirect(value: unknown): value is CastDirectResponse {
  if (!value || typeof value !== "object" || !("url" in value) || typeof value.url !== "string" ||
      !/^https?:\/\//i.test(value.url) || !("content_type" in value) || typeof value.content_type !== "string" ||
      !("expires_at" in value) || typeof value.expires_at !== "string") return false;
  if (!("decryption" in value) || value.decryption == null) return true;
  const params = value.decryption;
  return typeof params === "object" && "cipher_suite" in params && params.cipher_suite === "aes256_gcm_v1" &&
    "source_object_id" in params && typeof params.source_object_id === "string" &&
    "file_key_b64" in params && typeof params.file_key_b64 === "string" &&
    "file_salt_b64" in params && typeof params.file_salt_b64 === "string" &&
    "chunk_size_bytes" in params && typeof params.chunk_size_bytes === "number" &&
    Number.isSafeInteger(params.chunk_size_bytes) && params.chunk_size_bytes > 0 &&
    "plaintext_size_bytes" in params && typeof params.plaintext_size_bytes === "number" &&
    Number.isSafeInteger(params.plaintext_size_bytes) && params.plaintext_size_bytes > 0 &&
    "ciphertext_size_bytes" in params && Number.isSafeInteger(params.ciphertext_size_bytes) &&
    params.ciphertext_size_bytes === ciphertextSizeForPlaintext(params.plaintext_size_bytes, params.chunk_size_bytes);
}

function failureNote(error: unknown): string {
  if (error instanceof DirectS3TransportError) return "Direct storage streaming is unavailable";
  if (error instanceof Error && /^Direct S3 fetch failed \(\d{3}\)$/.test(error.message)) return error.message;
  return "Couldn't verify or play the encrypted file on this receiver.";
}

export async function resolveCastSource(
  contentUrl: string, deps: ResolveDeps, lifetime: AbortController,
): Promise<ResolvedSource> {
  const worker = (note: string | null): ResolvedSource => ({ url: contentUrl, mode: "worker", note });
  const parsed = castTokenFromUrl(contentUrl);
  if (!parsed?.stream) return worker(null);

  const { signal } = lifetime;
  let direct: unknown;
  try {
    const origin = new URL(contentUrl).origin;
    const response = await deps.fetch(`${origin}/api/v1/cast/direct/${parsed.token}`, {
      cache: "no-store", credentials: "omit", signal,
    });
    if (response.status === 404) return worker(null);
    if (!response.ok) return worker(`Direct S3 refused (${response.status})`);
    direct = await response.json();
  } catch {
    return worker("Direct S3 lookup failed");
  }
  if (signal.aborted) return worker(null);
  if (!isDirect(direct)) return worker("Invalid direct S3 response");
  const deadline = Date.parse(direct.expires_at);
  const remaining = deadline - Date.now();
  if (!(remaining > 0)) return worker("Direct S3 link expired");
  if (!direct.decryption) return { url: direct.url, mode: "direct", note: null };

  const encrypted = { ...direct, decryption: direct.decryption };
  const timer = setTimeout(() => lifetime.abort(), remaining);
  signal.addEventListener("abort", () => clearTimeout(timer), { once: true });
  const failures: string[] = [];
  const attempts = [deps.serviceWorkerUrl];
  if (direct.decryption.ciphertext_size_bytes <= MAX_MEDIA_BLOB_BYTES) attempts.push(deps.blobUrl);
  for (const attempt of attempts) {
    if (signal.aborted) break;
    try {
      const url = await attempt(encrypted, signal);
      if (Date.now() >= deadline) lifetime.abort();
      if (url.startsWith("blob:")) {
        const revoke = () => URL.revokeObjectURL(url);
        if (signal.aborted) revoke();
        else signal.addEventListener("abort", revoke, { once: true });
      }
      if (!signal.aborted) return { url, mode: "direct-encrypted", note: null };
    } catch (error) {
      failures.push(failureNote(error));
    }
  }
  if (signal.aborted) return worker("Direct S3 link expired");
  lifetime.abort();
  return worker(`Couldn't decrypt on the receiver: ${[...new Set(failures)].join("; ")}`);
}
