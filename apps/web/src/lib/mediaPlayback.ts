import type { CreatePlaybackSessionRequest, PlaybackSessionResponse, RenewedPlaybackDto } from "@prism/api-client";
import { DirectS3TransportError, fetchAndDecryptDirectS3ToBlobUrl } from "@prism/player";
import { MAX_MEDIA_BLOB_BYTES, openBrowserMedia } from "./browserMedia";
import { readerFetch } from "./linkRenewal";
import { progressOwner } from "./progressSync";
import { prismClient } from "./store";

type MediaPlayback = { session: PlaybackSessionResponse } & (
  | { kind: "session" }
  | { kind: "local"; url: string }
  | { kind: "direct"; url: string; renew: (link: RenewedPlaybackDto) => Promise<string> }
);

interface PlaybackOptions {
  signal: AbortSignal;
  owner: string | null;
  player: "mpv" | "video" | "audio";
  onFileSelected?: (fileId: string) => void;
}

export async function openMediaPlayback(
  request: CreatePlaybackSessionRequest,
  { signal, owner, player, onFileSelected }: PlaybackOptions,
): Promise<MediaPlayback> {
  const checkOwner = () => {
    signal.throwIfAborted();
    if (!owner || owner !== progressOwner()) throw new Error("The active playback profile changed.");
  };
  const releaseOnClose = (release: () => void) => {
    if (signal.aborted || owner !== progressOwner()) release();
    else signal.addEventListener("abort", release, { once: true });
    checkOwner();
  };
  const negotiate = async (options: CreatePlaybackSessionRequest) => {
    checkOwner();
    const session = await prismClient.createPlaybackSession(options);
    if (session.delivery === "worker_hls") {
      releaseOnClose(() => void prismClient.stopTranscode(session.session_id).catch(() => {}));
    } else {
      checkOwner();
    }
    return session;
  };

  const session = await negotiate(request);
  onFileSelected?.(session.media_file_id);
  if (player === "mpv" || session.delivery !== "s3_direct") return { kind: "session", session };
  const { stream_url: url, decryption } = session;
  if (!decryption) return { kind: "direct", session, url, renew: async (link) => link.stream_url };

  const mime = player === "audio" ? "audio/mpeg" : "video/mp4";
  const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
  if (resolve) {
    const local = await resolve(url, decryption, mime);
    checkOwner();
    return {
      kind: "direct", session, url: local,
      renew: (link) => resolve(link.stream_url, link.decryption ?? decryption, mime),
    };
  }

  try {
    if (decryption.ciphertext_size_bytes > MAX_MEDIA_BLOB_BYTES) {
      const local = await openBrowserMedia({
        target: "player", url, decryption, contentType: mime, fetch: readerFetch(session), signal, checkOwner,
      });
      return { kind: "local", session, url: local };
    }
    const blob = await fetchAndDecryptDirectS3ToBlobUrl(url, decryption, mime, signal);
    releaseOnClose(() => URL.revokeObjectURL(blob));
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
