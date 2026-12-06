/**
 * Service worker for Prism's Cast receiver (scope `/cast-receiver/`). It answers the player's
 * range requests for `/cast-receiver/media/<id>?d=<descriptor>` by fetching only the needed
 * PrismCrypt chunks from the presigned S3 URL and decrypting them, so a whole movie streams with a
 * small memory footprint and no worker media bytes. The descriptor (S3 URL, key, content type) is
 * in the URL, so the worker keeps no state and survives being restarted; these requests are
 * answered here and never reach the network.
 */
import { EncryptedS3RangeReader, serveDecryptedRange } from "@prism/player";
import { MEDIA_PATH, decodeDescriptor, type CastDirect } from "./resolve";

interface ExtendableEvent extends Event {
  waitUntil(p: Promise<unknown>): void;
}
interface FetchEvent extends Event {
  request: Request;
  respondWith(r: Promise<Response>): void;
}
interface SwScope {
  skipWaiting(): Promise<void>;
  clients: { claim(): Promise<void> };
  addEventListener(type: "install" | "activate", fn: (e: ExtendableEvent) => void): void;
  addEventListener(type: "fetch", fn: (e: FetchEvent) => void): void;
}

const sw = self as unknown as SwScope;
// About 6 MiB of decrypted 64 KiB chunks per file; the player reads ahead in order.
const MAX_CACHED_CHUNKS = 96;
const readers = new Map<string, { reader: EncryptedS3RangeReader; contentType: string }>();

sw.addEventListener("install", (e) => e.waitUntil(sw.skipWaiting()));
sw.addEventListener("activate", (e) => e.waitUntil(sw.clients.claim()));

function readerFor(encoded: string): { reader: EncryptedS3RangeReader; contentType: string } {
  const hit = readers.get(encoded);
  if (hit) return hit;
  const direct = decodeDescriptor<CastDirect>(encoded);
  if (!direct.decryption) throw new Error("descriptor has no PrismCrypt parameters");
  const entry = {
    reader: new EncryptedS3RangeReader(direct.url, direct.decryption, undefined, { maxCachedChunks: MAX_CACHED_CHUNKS }),
    contentType: direct.content_type,
  };
  readers.clear(); // one file plays at a time
  readers.set(encoded, entry);
  return entry;
}

async function answer(request: Request, encoded: string): Promise<Response> {
  try {
    const { reader, contentType } = readerFor(encoded);
    const reply = await serveDecryptedRange(reader, request.headers.get("Range"), contentType);
    const body = request.method === "HEAD" ? null : (reply.body as Uint8Array<ArrayBuffer>);
    return new Response(body, { status: reply.status, headers: reply.headers });
  } catch (err) {
    const text = err instanceof Error ? err.message : String(err);
    return new Response(`Prism receiver couldn't decrypt this range: ${text}`, { status: 502 });
  }
}

sw.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (!MEDIA_PATH.test(url.pathname)) return;
  const encoded = url.searchParams.get("d");
  if (!encoded) return;
  e.respondWith(answer(e.request, encoded));
});
