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

function conversionFailure(request: unknown) {
  if (!(request instanceof XMLHttpRequest)) return null;
  const body: unknown = request.response;
  if (body instanceof ArrayBuffer && body.byteLength > 1024) return null;
  const text = body instanceof ArrayBuffer ? new TextDecoder().decode(body) : body;
  if (typeof text !== "string" || text.length > 1024) return null;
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
  const url = prismClient.absoluteUrl(session.stream_url);
  const startMs = session.stream_start_ms ?? positionMs;
  const durationMs = session.duration_ms ?? 0;
  const targetMs = durationMs > 0 ? Math.min(positionMs, durationMs) : positionMs;
  if (!HlsPlayer.isSupported()) {
    media.addEventListener("error", onNativeError, { signal });
    media.src = nativeHlsUrl(session);
    bindNativeHlsTimeline(media, { startMs, durationMs, targetMs, reopen, signal });
    return;
  }

  const hls = new HlsPlayer({
    startPosition: (targetMs - startMs) / 1000,
    timelineOffset: startMs / 1000,
    xhrSetup: (xhr) => {
      if (accessToken) xhr.setRequestHeader("Authorization", `Bearer ${accessToken}`);
    },
  });
  let generatedEndMs = Infinity;
  hls.on(HlsPlayer.Events.LEVEL_UPDATED, (_, { details }) => {
    generatedEndMs = details.live ? Math.round(details.edge * 1000) : Infinity;
  });
  hls.on(HlsPlayer.Events.ERROR, (_, data) => {
    if (signal.aborted) return;
    const status = data.response?.code;
    if (status === 404 || status === 500) {
      const failure = conversionFailure(data.networkDetails);
      if (failure?.code === "transcode_copy_over_limit") {
        if (retryCappedVideo?.()) return;
        return fail(failure.message);
      }
      if (failure && (failure.code === "transcode_encode_over_limit" || status === 404 || data.fatal)) {
        return fail(failure.message);
      }
    }
    const message = streamFailure(status);
    if (message) return fail(message);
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
