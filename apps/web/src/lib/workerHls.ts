import type { PlaybackSessionResponse } from "@prism/api-client";
import { bindNativeHlsTimeline } from "@prism/player";
import { prismClient } from "./store";

interface WorkerHlsOptions {
  media: HTMLMediaElement;
  session: PlaybackSessionResponse;
  accessToken: string | null;
  positionMs: number;
  signal: AbortSignal;
  reopen: (positionMs: number) => void;
  retryFormat: () => boolean;
  retryCappedVideo?: () => boolean;
  fail: (message: string) => void;
  onNativeError: () => void;
}

const MAX_FAILURE_BYTES = 1024;

function conversionFailure(request: unknown) {
  if (!(request instanceof XMLHttpRequest)) return null;
  const body: unknown = request.response;
  if (body instanceof ArrayBuffer && body.byteLength > MAX_FAILURE_BYTES) return null;
  const text = body instanceof ArrayBuffer ? new TextDecoder().decode(body) : body;
  if (typeof text !== "string" || text.length > MAX_FAILURE_BYTES) return null;
  try {
    const error: unknown = JSON.parse(text);
    if (!error || typeof error !== "object" || !("code" in error)) return null;
    if (error.code !== "transcode_error" && error.code !== "transcode_copy_over_limit" &&
        error.code !== "transcode_encode_over_limit") return null;
    if ("message" in error && typeof error.message === "string" && error.message.trim()) {
      return { code: error.code, message: error.message };
    }
  } catch {
    return null;
  }
  return null;
}

function streamFailure(status: number | undefined) {
  switch (status) {
    case 401: return "Your sign-in expired. Sign in again.";
    case 403: return "You no longer have access to this stream.";
    case 404:
    case 410: return "This stream ended.";
    default: return null;
  }
}

export function nativeHlsUrl(session: PlaybackSessionResponse) {
  if (!session.native_hls_url) throw new Error("Update the worker to play converted media in this player.");
  return prismClient.absoluteUrl(session.native_hls_url);
}

export async function attachWorkerHls({
  media, session, accessToken, positionMs, signal, reopen, retryFormat, retryCappedVideo, fail, onNativeError,
}: WorkerHlsOptions) {
  const { default: HlsPlayer } = await import("hls.js");
  signal.throwIfAborted();
  const relayed = prismClient.isUsingRelay;
  const url = relayed ? nativeHlsUrl(session) : prismClient.absoluteUrl(session.stream_url);
  const startMs = session.stream_start_ms ?? positionMs;
  const durationMs = session.duration_ms ?? 0;
  const targetMs = durationMs > 0 ? Math.min(positionMs, durationMs) : positionMs;
  const handleFailure = (status: number | undefined, request: unknown, fatal: boolean) => {
    if (status === 404 || status === 500) {
      const failure = conversionFailure(request);
      if (failure && (failure.code !== "transcode_error" || status === 404 || fatal)) {
        if (failure.code === "transcode_copy_over_limit" && retryCappedVideo?.()) return true;
        fail(failure.message);
        return true;
      }
    }
    const message = streamFailure(status);
    if (!message) return false;
    fail(message);
    return true;
  };
  if (!HlsPlayer.isSupported()) {
    const nativeUrl = nativeHlsUrl(session);
    media.addEventListener("error", () => {
      if (!media.error || media.error.code === MediaError.MEDIA_ERR_ABORTED) return;
      const request = new XMLHttpRequest();
      request.open("GET", nativeUrl);
      const cancel = () => request.abort();
      const timeout = window.setTimeout(cancel, 3000);
      signal.addEventListener("abort", cancel, { once: true });
      request.onprogress = (event) => {
        if (event.loaded > MAX_FAILURE_BYTES) cancel();
      };
      request.onloadend = () => {
        window.clearTimeout(timeout);
        signal.removeEventListener("abort", cancel);
        if (signal.aborted) return;
        if (request.status === 401) return fail("This playback link expired.");
        if (!handleFailure(request.status, request, true)) onNativeError();
      };
      request.send();
    }, { once: true, signal });
    media.setAttribute("data-native-hls", "");
    signal.addEventListener("abort", () => media.removeAttribute("data-native-hls"), { once: true });
    media.src = nativeUrl;
    bindNativeHlsTimeline(media, { startMs, durationMs, targetMs, reopen, signal });
    return;
  }

  const startPosition = (targetMs - startMs) / 1000;
  const timelineOffset = startMs / 1000;
  const hls = new HlsPlayer({
    startPosition,
    timelineOffset,
    // Worker playlists have no interstitials. Their scheduler can replace the
    // relative start with a live position when MediaSource attaches late.
    enableInterstitialPlayback: false,
    xhrSetup: (xhr) => {
      if (accessToken && !relayed) xhr.setRequestHeader("Authorization", `Bearer ${accessToken}`);
    },
  });
  let generatedEndMs = Infinity;
  let fragmentRequested = false;
  hls.once(HlsPlayer.Events.FRAG_LOADING, () => { fragmentRequested = true; });
  hls.on(HlsPlayer.Events.LEVEL_UPDATED, (_, { details }) => {
    // Before the first media timestamps arrive, hls.js can add the previous
    // playlist's start on top of timelineOffset on reload. Our EVENT playlists
    // always retain segment zero. Anchor it once on the original file clock.
    if (timelineOffset && details.type === "EVENT" && details.startSN === 0 &&
        !details.PTSKnown && details.fragmentStart !== timelineOffset) {
      for (const fragment of details.fragments) fragment.setStart(timelineOffset + fragment.playlistOffset);
    }
    generatedEndMs = details.live ? Math.round(details.edge * 1000) : Infinity;
    // A refresh before MediaSource opens can also reset the requested start.
    // Never restart a pending fragment, a user seek or a quality switch.
    if (!fragmentRequested && details.live && hls.startPosition !== startPosition) hls.startLoad(startPosition);
  });
  hls.on(HlsPlayer.Events.ERROR, (_, data) => {
    if (signal.aborted || handleFailure(data.response?.code, data.networkDetails, data.fatal)) return;
    if (!data.fatal) return;
    if (data.details === HlsPlayer.ErrorDetails.BUFFER_ADD_CODEC_ERROR ||
        data.details === HlsPlayer.ErrorDetails.BUFFER_INCOMPATIBLE_CODECS_ERROR ||
        data.details === HlsPlayer.ErrorDetails.MANIFEST_INCOMPATIBLE_CODECS_ERROR) {
      if (retryFormat()) return;
      return fail("This browser can't play the stream's format. Try another version or browser.");
    }
    fail(`Couldn't play the stream (${data.details}).`);
  });
  media.addEventListener("seeking", () => {
    if (!media.readyState) return;
    const seekMs = Math.round(media.currentTime * 1000);
    if (seekMs < startMs - 1 || seekMs >= generatedEndMs) reopen(seekMs);
  }, { signal });
  signal.addEventListener("abort", () => hls.destroy(), { once: true });
  hls.loadSource(url);
  hls.attachMedia(durationMs > 0 ? { media, overrides: { duration: durationMs / 1000 } } : media);
  media.currentTime = targetMs / 1000;
}
