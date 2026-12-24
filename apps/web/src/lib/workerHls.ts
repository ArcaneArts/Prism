import type { PlaybackSessionResponse } from "@prism/api-client";
import { bindNativeHlsTimeline, EARLY_END_MS, mediaPositionMs } from "@prism/player";
import { prismClient } from "./store";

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
  fail: (message: string) => void;
  onNativeError: () => void;
}

const MAX_FAILURE_BYTES = 1024;
// The worker keeps an unread conversion for at least a minute.
const LONG_PAUSE_MS = 50_000;
const STALL_CHECK_MS = 4_000;
const LOW_BUFFER_S = 10;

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

function secondsAhead(media: HTMLMediaElement): number {
  const { buffered, currentTime } = media;
  for (let i = 0; i < buffered.length; i++) {
    if (buffered.start(i) <= currentTime && currentTime <= buffered.end(i)) return buffered.end(i) - currentTime;
  }
  return 0;
}

/** Requests a conversion's playlist to learn whether it still exists. Status 0 means no answer. */
function askWorker(url: string, signal: AbortSignal): Promise<XMLHttpRequest> {
  return new Promise((resolve) => {
    const request = new XMLHttpRequest();
    request.open("GET", url);
    const cancel = () => request.abort();
    const timeout = window.setTimeout(cancel, 3000);
    signal.addEventListener("abort", cancel, { once: true });
    request.onprogress = (event) => {
      if (event.loaded > MAX_FAILURE_BYTES) cancel();
    };
    request.onloadend = () => {
      window.clearTimeout(timeout);
      signal.removeEventListener("abort", cancel);
      resolve(request);
    };
    request.send();
  });
}

/** The worker cleared this conversion (410), or restarted and no longer knows it (401). */
function cleared(status: number | undefined): boolean {
  return status === 410 || status === 401;
}

/** Why a player that hides network errors reported the end of a conversion too early. */
export async function earlyEnd(session: PlaybackSessionResponse, signal: AbortSignal): Promise<"cleared" | "stopped" | null> {
  const { status } = await askWorker(nativeHlsUrl(session), signal);
  return cleared(status) ? "cleared" : status === 404 ? "stopped" : null;
}

export async function attachWorkerHls({
  media, session, positionMs, signal, reopen, retryFormat, retryCappedVideo, resume, fail, onNativeError,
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
  const handleFailure = (status: number | undefined, request: unknown, fatal: boolean) => {
    if (cleared(status) && delivered && resume()) return true;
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
      void askWorker(url, signal).then((request) => {
        if (!signal.aborted && !handleFailure(request.status, request, true)) unexplained();
      });
    };
    media.addEventListener("error", () => {
      if (media.error && media.error.code !== MediaError.MEDIA_ERR_ABORTED) diagnose(onNativeError);
    }, { once: true, signal });
    // A lost segment raises no error. The player plays out its buffer and freezes. All it reports
    // is `stalled`, which a slow connection and a finished download also cause. So ask only when
    // the buffer is nearly gone short of the end. Never ask while paused: reopening would start a
    // conversion nobody is watching.
    let watch: number | undefined;
    const stopWatching = () => {
      window.clearInterval(watch);
      watch = undefined;
    };
    media.addEventListener("stalled", () => {
      watch ??= window.setInterval(() => {
        const ahead = secondsAhead(media);
        const complete = durationMs > 0 && mediaPositionMs(media) + ahead * 1000 > durationMs - EARLY_END_MS;
        if (!media.paused && ahead < LOW_BUFFER_S && !complete) diagnose(() => {});
      }, STALL_CHECK_MS);
    }, { signal });
    media.addEventListener("progress", stopWatching, { signal });
    signal.addEventListener("abort", stopWatching, { once: true });
    // After a long pause this player keeps its buffer and says nothing about a cleared stream. A
    // seek then drops its clock to zero. Ask as playback resumes, without holding it up.
    let pausedSince: number | null = Date.now();
    media.addEventListener("pause", () => { pausedSince = Date.now(); }, { signal });
    const checkAfterPause = () => {
      if (pausedSince === null) return;
      const paused = Date.now() - pausedSince;
      pausedSince = media.paused ? Date.now() : null;
      if (paused > LONG_PAUSE_MS) diagnose(() => {});
    };
    media.addEventListener("play", checkAfterPause, { signal });
    media.addEventListener("seeking", checkAfterPause, { signal });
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
