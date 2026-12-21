import { fetchAndDecryptDirectS3ToBlobUrl } from "@prism/player";
import { openBrowserMedia } from "../lib/browserMedia";
import type { ReceiverMode } from "./resolve";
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

declare const cast: CafNamespace | undefined;
if (typeof cast !== "undefined" && cast?.framework) {
  startReceiver(cast, {
    fetch: (input, init) => fetch(input, init), show,
    serviceWorkerUrl: (direct, signal) => openBrowserMedia({
      target: "cast", url: direct.url, decryption: direct.decryption, contentType: direct.content_type,
      fetch, signal, checkOwner: () => {
        signal.throwIfAborted();
        if (Date.now() >= Date.parse(direct.expires_at)) throw new Error("Direct S3 link expired");
      },
    }),
    blobUrl: (direct, signal) => fetchAndDecryptDirectS3ToBlobUrl(direct.url, direct.decryption, direct.content_type, signal),
  });
  if (statusEl) statusEl.textContent = "Ready to cast";
} else {
  show("error", "The Cast receiver framework didn't load.");
}
