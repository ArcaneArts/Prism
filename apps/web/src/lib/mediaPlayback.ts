import type { CreatePlaybackSessionRequest, PlaybackSessionResponse, RenewedPlaybackDto } from "@prism/api-client";
import { DirectS3TransportError, fetchAndDecryptDirectS3ToBlobUrl } from "@prism/player";
import { MAX_MEDIA_BLOB_BYTES, openBrowserMedia } from "./browserMedia";
import { getDevicePlaybackPref, getStreamingLimit } from "./devicePlaybackPrefs";
import { openSession } from "./downloads";
import { readerFetch } from "./linkRenewal";
import { canDecrypt } from "./localCrypto";
import { progressOwner } from "./progressOwner";
import { prismClient } from "./store";

export type MediaPlayback = { session: PlaybackSessionResponse } & (
  | { kind: "session" }
  | { kind: "local"; url: string }
  | { kind: "direct"; url: string; renew: (link: RenewedPlaybackDto) => Promise<string> }
);

interface PlaybackOptions {
  signal: AbortSignal;
  owner: string | null;
  player: "mpv" | "video" | "audio";
  onRenewalDenied: (message: string) => void;
  onFileSelected?: (fileId: string) => void;
}

export function createMediaPlayback() {
  let released = Promise.resolve();
  return (request: CreatePlaybackSessionRequest, options: PlaybackOptions) => {
    const { signal, owner } = options;
    const negotiate = async (body: CreatePlaybackSessionRequest) => {
      const opening = released.then(() => {
        checkOwner(options);
        return openSession(body);
      });
      released = opening.then(async (session) => {
        if (session.delivery !== "worker_hls") return;
        if (!signal.aborted && owner === progressOwner()) {
          await new Promise<void>((resolve) => signal.addEventListener("abort", () => resolve(), { once: true }));
        }
        await prismClient.stopTranscode(session.session_id);
      }).catch(() => {});
      const session = await opening;
      checkOwner(options);
      return session;
    };
    const capabilities = { ...request.capabilities };
    if (getDevicePlaybackPref("stereo")) {
      capabilities.max_audio_channels = Math.min(capabilities.max_audio_channels ?? 2, 2);
    }
    if (options.player !== "audio" && getDevicePlaybackPref("sdr")) {
      capabilities.requires_sdr = true;
    }
    const limit = getStreamingLimit(options.player === "audio" ? "listen" : "watch");
    if (limit !== null) capabilities.max_bitrate_bps = Math.min(capabilities.max_bitrate_bps ?? limit, limit);
    // mpv decrypts by itself.
    if (options.player !== "mpv" && !canDecrypt()) capabilities.supports_s3_direct_decrypt = false;
    return openMediaPlayback({ ...request, capabilities }, options, negotiate);
  };
}

function checkOwner({ signal, owner }: PlaybackOptions) {
  signal.throwIfAborted();
  if (!owner || owner !== progressOwner()) throw new Error("The active playback profile changed.");
}

async function openMediaPlayback(
  request: CreatePlaybackSessionRequest,
  options: PlaybackOptions,
  negotiate: (body: CreatePlaybackSessionRequest) => Promise<PlaybackSessionResponse>,
): Promise<MediaPlayback> {
  const { signal, owner, player, onFileSelected } = options;
  const session = await negotiate(request);
  onFileSelected?.(session.media_file_id);
  if (player === "mpv" || session.delivery !== "s3_direct") return { kind: "session", session };
  const { stream_url: url, decryption } = session;
  if (!decryption) return { kind: "direct", session, url, renew: async (link) => link.stream_url };

  const mime = player === "audio" ? "audio/mpeg" : "video/mp4";
  const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
  if (resolve) {
    const local = await resolve(url, decryption, mime, signal);
    checkOwner(options);
    return {
      kind: "direct", session, url: local,
      renew: (link) => resolve(link.stream_url, link.decryption ?? decryption, mime, signal),
    };
  }

  try {
    if (decryption.ciphertext_size_bytes > MAX_MEDIA_BLOB_BYTES) {
      const local = await openBrowserMedia({
        target: "player", url, decryption, contentType: mime, signal,
        fetch: readerFetch(session, (message) => {
          if (!signal.aborted && owner === progressOwner()) options.onRenewalDenied(message);
        }),
        checkOwner: () => checkOwner(options),
      });
      return { kind: "local", session, url: local };
    }
    const blob = await fetchAndDecryptDirectS3ToBlobUrl(url, decryption, mime, signal);
    if (signal.aborted || owner !== progressOwner()) URL.revokeObjectURL(blob);
    else signal.addEventListener("abort", () => URL.revokeObjectURL(blob), { once: true });
    checkOwner(options);
    return { kind: "local", session, url: blob };
  } catch (error) {
    if (!(error instanceof DirectS3TransportError)) throw error;
    const fallback = await negotiate({
      ...request,
      media_file_id: session.media_file_id,
      capabilities: { ...request.capabilities, supports_s3_direct_decrypt: false },
    });
    if (fallback.delivery === "s3_direct") throw error;
    const reason = fallback.delivery === "worker_stream"
      ? `${error.message} The worker is decrypting the stream.`
      : fallback.decision_reason;
    return { kind: "session", session: { ...fallback, decision_reason: reason } };
  }
}
