/**
 * Prism's Cast receiver (CAF Web Receiver). Senders launch it when the worker has a receiver app
 * ID configured. On each LOAD it asks the worker whether the cast link is `direct`; if so it plays
 * the file straight from S3, decrypting PrismCrypt on the device (through its service worker, or a
 * whole-file blob when that isn't available). Otherwise, or after any error, it plays the worker
 * stream the sender sent. It reports what it's doing to the sender over `PRISM_CAST_NAMESPACE`.
 */
import { fetchAndDecryptDirectS3ToBlobUrl } from "@prism/player";
import { controlMediaPage } from "../lib/browserMedia";
import { mediaUrl, type CastDirect, type ReceiverMode } from "./resolve";
import { startReceiver, type CafNamespace } from "./receiver";

const MODE_TEXT: Record<ReceiverMode, string> = {
  "direct-encrypted": "Playing from S3, decrypted on this device",
  direct: "Playing from S3",
  worker: "Streaming from your Prism server",
};

const statusEl = document.getElementById("prism-receiver-status");

function show(mode: ReceiverMode | "error", note: string | null) {
  if (!statusEl) return;
  statusEl.dataset.mode = mode;
  statusEl.textContent = mode === "error" ? (note ?? "Playback failed") : MODE_TEXT[mode] + (note ? ` · ${note}` : "");
}

async function serviceWorkerUrl(direct: CastDirect): Promise<string> {
  await controlMediaPage("/cast-receiver/sw.js", "/cast-receiver/");
  // Read the first bytes through the worker before handing it to the player.
  const url = mediaUrl(direct);
  const probe = await fetch(url, { headers: { Range: "bytes=0-15" } });
  if (probe.status !== 206) throw new Error(`service worker answered ${probe.status}: ${await probe.text()}`);
  return url;
}

function blobUrl(direct: CastDirect): Promise<string> {
  return fetchAndDecryptDirectS3ToBlobUrl(direct.url, direct.decryption!, direct.content_type);
}

const cast = (window as unknown as { cast?: CafNamespace }).cast;
if (cast?.framework) {
  startReceiver(cast, { fetch: (i, init) => fetch(i, init), serviceWorkerUrl, blobUrl, show });
  if (statusEl) statusEl.textContent = "Ready to cast";
} else {
  show("error", "The Cast receiver framework didn't load.");
}
