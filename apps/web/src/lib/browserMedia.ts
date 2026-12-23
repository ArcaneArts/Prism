import type { S3DecryptionParamsDto } from "@prism/api-client";
import { describeMediaRange, DirectS3TransportError, EncryptedS3RangeReader, isInterruptedS3Read } from "@prism/player";

export const MEDIA_PATH = "/prism-media/";
export const MAX_MEDIA_BLOB_BYTES = 2 * 1024 * 1024;
const READ_BYTES = 512 * 1024;
const CACHE_BYTES = 2 * 1024 * 1024;
const streams = new Map<string, (range: string | null, port: MessagePort) => void>();

function onMediaRequest(event: MessageEvent<unknown>) {
  const { data, ports: [port] } = event;
  if (!port || event.source !== navigator.serviceWorker.controller || !data || typeof data !== "object" ||
      !("type" in data) || data.type !== "prism-media" || !("path" in data) || typeof data.path !== "string" ||
      !("range" in data) || !(data.range === null || typeof data.range === "string")) return;
  const serve = streams.get(data.path);
  if (serve) serve(data.range, port);
  else {
    port.postMessage(null);
    port.close();
  }
}

async function controlMediaPage(scriptPath: string, scope: string, signal: AbortSignal) {
  const script = new URL(scriptPath, location.origin).href;
  try {
    const workers = navigator.serviceWorker;
    signal.throwIfAborted();
    const registration = workers.register(script, { scope });
    await new Promise<void>((resolve, reject) => {
      const stop = () => {
        window.clearTimeout(timer);
        workers.removeEventListener("controllerchange", changed);
        signal.removeEventListener("abort", fail);
      };
      const fail = () => { stop(); reject(new Error("Media worker did not start.")); };
      const changed = () => {
        if (workers.controller?.scriptURL !== script) return;
        stop();
        resolve();
      };
      const timer = window.setTimeout(fail, 5000);
      workers.addEventListener("controllerchange", changed);
      signal.addEventListener("abort", fail, { once: true });
      registration.then(changed, fail);
    });
  } catch {
    signal.throwIfAborted();
    throw new DirectS3TransportError("This browser couldn't start the local media stream.");
  }
}

export async function openBrowserMedia(options: {
  target: "player" | "cast";
  url: string;
  decryption: S3DecryptionParamsDto;
  contentType: string;
  fetch: typeof fetch;
  signal: AbortSignal;
  checkOwner: () => void;
}): Promise<string> {
  const { url, decryption, contentType, signal, checkOwner } = options;
  const cast = options.target === "cast";
  if (cast) await controlMediaPage("/cast-receiver/sw.js?v=2", "/cast-receiver/", signal);
  else await controlMediaPage("/prism-media-sw.js", "/", signal);
  navigator.serviceWorker.addEventListener("message", onMediaRequest);
  checkOwner();
  const reader = new EncryptedS3RangeReader(url, decryption, options.fetch, {
    maxCachedChunks: Math.max(1, Math.floor(CACHE_BYTES / decryption.chunk_size_bytes)),
  });
  const header = await reader.readRange(0, 12, signal);
  const signature = String.fromCharCode(...header);
  const type = contentType.startsWith("audio/") ? "audio" : "video";
  const mime = signature.startsWith("\x1a\x45\xdf\xa3") ? `${type}/webm`
    : signature.startsWith("ftyp", 4) ? `${type}/mp4`
    : signature.startsWith("fLaC") ? "audio/flac"
    : signature.startsWith("OggS") ? `${type}/ogg`
    : signature.startsWith("WAVE", 8) ? "audio/wav"
    : contentType;
  checkOwner();
  const path = (cast ? "/cast-receiver/media/" : MEDIA_PATH) + crypto.randomUUID();
  let previous = Promise.resolve();
  streams.set(path, (range, port) => {
    try {
      checkOwner();
    } catch {
      port.postMessage(null);
      port.close();
      return;
    }
    const info = describeMediaRange(reader.plaintextLength, range, mime);
    let offset = info.start;
    const request = new AbortController();
    const close = () => {
      signal.removeEventListener("abort", cancel);
      port.close();
    };
    const cancel = () => {
      request.abort();
      port.postMessage(null);
      close();
    };
    signal.addEventListener("abort", cancel, { once: true });
    port.onmessage = ({ data }: MessageEvent<unknown>) => {
      if (data !== "read") {
        cancel();
        return;
      }
      previous = previous.then(async () => {
        checkOwner();
        const end = Math.min(offset + READ_BYTES, info.end);
        // Keep an open stream at the same offset through one interrupted
        // read. The reader authenticates the entire replacement before use.
        const read = () => reader.readRange(offset, end, request.signal);
        const bytes = await read().catch((error: unknown) => {
          if (!isInterruptedS3Read(error)) throw error;
          request.signal.throwIfAborted();
          checkOwner();
          return read();
        });
        request.signal.throwIfAborted();
        checkOwner();
        offset = end;
        port.postMessage(bytes, [bytes.buffer]);
        if (end === info.end) close();
      }).catch(cancel);
    };
    port.postMessage(info);
  });
  signal.addEventListener("abort", () => streams.delete(path), { once: true });
  return new URL(path, location.origin).href;
}
