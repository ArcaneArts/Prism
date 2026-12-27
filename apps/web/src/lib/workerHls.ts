import type { PlaybackSessionResponse } from "@prism/api-client";
import { bindNativeHlsTimeline, EARLY_END_MS, mediaPositionMs } from "@prism/player";
import { prismClient } from "./store";
import { CONNECTION_LOST, MAX_FAILURE_BYTES, askWorker, awaitWorker, cleared, unreachable, watchNativeHlsStart, watchQuietPlayer } from "./workerStream";

interface WorkerHlsOptions {
  media: HTMLMediaElement;
  session: PlaybackSessionResponse;
  positionMs: number;
  signal: AbortSignal;
  reopen: (positionMs: number) => void;
  retryFormat: () => boolean;
  retryCappedVideo?: () => boolean;
  /** Opens a new conversion where playback is, after the worker cleared this one. */
  resume: () => boolean;
  /** The worker stopped answering, or answers again. */
  onOutage: (away: boolean) => void;
  fail: (message: string) => void;
  onNativeError: () => void;
}

// Lets hls.js ask for the next segment before it is ready. A film that starts on one segment would
// otherwise run dry. WebKit's own player can't cope with such playlists at 1.25x, so it never asks.
const WAITING_PLAYLIST = "application/vnd.apple.mpegurl;reload=wait";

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

export function streamFailure(status: number | undefined) {
  switch (status) {
    case 401: return "This playback link expired.";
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
  media, session, positionMs, signal, reopen, retryFormat, retryCappedVideo, resume, onOutage, fail, onNativeError,
}: WorkerHlsOptions) {
  const { default: HlsPlayer } = await import("hls.js");
  signal.throwIfAborted();
  // The private link outlives the access token, so a refresh never interrupts a conversion.
  const url = nativeHlsUrl(session);
  const startMs = session.stream_start_ms ?? positionMs;
  const durationMs = session.duration_ms ?? 0;
  const targetMs = durationMs > 0 ? Math.min(positionMs, durationMs) : positionMs;
  // A long pause can outlive the conversion. That is no reason to stop a film that was playing. A
  // stream someone stopped is 404. One that never delivered a frame would only fail again.
  let delivered = false;
  media.addEventListener("loadeddata", () => { delivered = true; }, { once: true, signal });
  let waiting = false;
  /** Never starts a conversion nobody is watching, for example when a laptop wakes up. */
  const resumeWhenWanted = () => {
    if (!media.paused || media.ended) return resume();
    if (!waiting) for (const event of ["play", "seeking"]) media.addEventListener(event, resume, { once: true, signal });
    waiting = true;
    return true;
  };
  const handleFailure = (status: number | undefined, request: unknown, fatal: boolean) => {
    if (cleared(status) && delivered && resumeWhenWanted()) return true;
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
    // The browser's player hides why a stream failed, so ask the worker.
    const diagnose = (unexplained: () => void) => {
      void askWorker(url, signal).then(({ status, request }) => {
        if (!signal.aborted && !handleFailure(status, request, true)) unexplained();
      });
    };
    media.addEventListener("error", () => {
      if (!media.error || media.error.code === MediaError.MEDIA_ERR_ABORTED) return;
      void askWorker(url, signal).then((first) => {
        signal.throwIfAborted();
        if (!unreachable(first.status)) return first;
        onOutage(true);
        return awaitWorker(url, signal);
      }).then((answer) => {
        if (!answer) fail(CONNECTION_LOST);
        else if (!handleFailure(answer.status, answer.request, true)) onNativeError();
      }).catch(() => undefined);
    }, { once: true, signal });
    watchQuietPlayer({ media, durationMs, signal, check: () => diagnose(() => {}) });
    // WebKit also reports a stream that lost its remaining segments as ended. Catch that before
    // the queue or Up Next hears it, and pass a real end on.
    let endChecked = false;
    document.addEventListener("ended", (event) => {
      if (event.target !== media || endChecked || !durationMs) return;
      if (mediaPositionMs(media) > durationMs - EARLY_END_MS) return;
      event.stopImmediatePropagation();
      diagnose(() => {
        endChecked = true;
        media.dispatchEvent(new Event("ended"));
        endChecked = false;
      });
    }, { capture: true, signal });
    media.setAttribute("data-native-hls", "");
    signal.addEventListener("abort", () => media.removeAttribute("data-native-hls"), { once: true });
    media.src = url;
    bindNativeHlsTimeline(media, { startMs, durationMs, targetMs, reopen, signal });
    if (targetMs === startMs) watchNativeHlsStart(media, signal);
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
    // Browsers send Accept to another origin without asking first, unlike a header of our own.
    xhrSetup: (request, address) => {
      request.open("GET", address);
      request.setRequestHeader("Accept", `${WAITING_PLAYLIST}, */*`);
    },
  });
  let generatedEndMs = Infinity;
  let fragmentRequested = false;
  let reconnecting = false;
  let reconnectedAt: number | null = null;
  hls.once(HlsPlayer.Events.FRAG_LOADING, () => { fragmentRequested = true; });
  hls.on(HlsPlayer.Events.LEVEL_UPDATED, (_, { details }) => {
    // When encoding barely keeps up, the first slow download can exhaust
    // a short segment before the player switches quality. Ask for six seconds
    // in that case. Keep the usual one-segment start for four seconds or more.
    // hls.js ignores the minimum once the playlist is complete.
    if (!fragmentRequested && targetMs === 0 && hls.levels.length > 1 && details.live && details.targetduration < 4) {
      hls.config.initialLiveManifestSize = Math.min(3, Math.ceil(6 / details.targetduration));
    }
    // Before the first media timestamps arrive, hls.js can add the previous
    // playlist's start on top of timelineOffset on reload. Our EVENT playlists
    // always retain segment zero. Anchor it once on the original file clock.
    if (timelineOffset && details.type === "EVENT" && details.startSN === 0 &&
        !details.PTSKnown && details.fragmentStart !== timelineOffset) {
      for (const fragment of details.fragments) fragment.setStart(timelineOffset + fragment.playlistOffset);
    }
    generatedEndMs = details.live ? Math.round(details.edge * 1000) : Infinity;
    // A refresh before MediaSource opens can also reset the requested start,
    // even the refresh that brings the finished playlist.
    // Never restart a pending fragment, a user seek or a quality switch.
    if (!fragmentRequested && hls.startPosition !== startPosition) hls.startLoad(startPosition);
  });
  hls.on(HlsPlayer.Events.ERROR, (_, data) => {
    if (signal.aborted || handleFailure(data.response?.code, data.networkDetails, data.fatal)) return;
    if (!data.fatal) return;
    if (reconnecting) return;
    if (data.type === HlsPlayer.ErrorTypes.NETWORK_ERROR && unreachable(data.response?.code) && delivered &&
        media.currentTime !== reconnectedAt) {
      // The worker may be restarting. What is buffered plays on in the meantime.
      reconnecting = true;
      onOutage(true);
      void awaitWorker(url, signal).then((answer) => {
        reconnecting = false;
        onOutage(false);
        reconnectedAt = media.currentTime;
        if (!answer) fail(CONNECTION_LOST);
        else if (!handleFailure(answer.status, answer.request, true)) hls.startLoad();
      }).catch(() => undefined);
      return;
    }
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
  // The file duration makes the whole timeline seekable while FFmpeg is
  // working. The last encoded audio packet can extend it by a few ms.
  // Shortening MediaSource on a late ENDLIST can strand Chromium at the end.
  let source: MediaSource | undefined;
  hls.on(HlsPlayer.Events.MEDIA_ATTACHED, (_, data) => { source = data.mediaSource; });
  hls.loadSource(url);
  hls.attachMedia(durationMs > 0 ? {
    media,
    overrides: {
      get duration() {
        const end = source?.duration;
        return end && Number.isFinite(end) ? Math.max(durationMs / 1000, end) : durationMs / 1000;
      },
    },
  } : media);
  media.currentTime = targetMs / 1000;
}
