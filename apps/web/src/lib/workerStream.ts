import { EARLY_END_MS, mediaPositionMs } from "@prism/player";

export const MAX_FAILURE_BYTES = 1024;
export const CONNECTION_LOST = "The connection to the stream was lost.";
/** As long as a worker may take to restart or a laptop to find its network again. */
export const OUTAGE_MS = 60_000;
export const OUTAGE_RETRY_MS = 2_000;
// The worker keeps an unread conversion for at least a minute.
const LONG_PAUSE_MS = 50_000;
const STALL_CHECK_MS = 4_000;
const LOW_BUFFER_S = 10;
/** Checks in a row that found an empty buffer although the worker answers. */
const STARVED_CHECKS = 3;
/** Checks of a seek made while paused. After that nobody is waiting for it. */
const PAUSED_SEEK_CHECKS = 5;

/** Where and when a player last reopened its stream by itself. */
export interface Resumed {
  positionMs: number;
  at: number;
}

/** Playback got nowhere since it last reopened by itself, so doing it again won't help. */
export function resumedInVain(last: Resumed | undefined, positionMs: number): boolean {
  return last !== undefined && Math.abs(positionMs - last.positionMs) < 1000 && Date.now() - last.at < 2 * OUTAGE_MS;
}

/** Nothing answered, or a relay did for a worker it can't reach. */
export function unreachable(status: number | undefined): boolean {
  return !status || status === 502 || status === 503 || status === 504;
}

/** The link ran out or the worker cleared the conversion (410), or it restarted and no longer knows it (401). */
export function cleared(status: number | undefined): boolean {
  return status === 410 || status === 401;
}

/** Status 0 means no answer. */
export interface WorkerAnswer {
  status: number;
  request: XMLHttpRequest;
}

/** Requests the start of a stream to learn whether it still exists. */
export function askWorker(url: string, signal: AbortSignal, method: "GET" | "HEAD" = "GET"): Promise<WorkerAnswer> {
  return new Promise((resolve) => {
    const request = new XMLHttpRequest();
    request.open(method, url);
    // A playlist is short anyway. A film isn't.
    if (method === "GET") request.setRequestHeader("Range", "bytes=0-0");
    const cancel = () => request.abort();
    const timeout = window.setTimeout(cancel, 3000);
    signal.addEventListener("abort", cancel, { once: true });
    // Cancelling the rest of a long answer also clears its status.
    let status = 0;
    request.onreadystatechange = () => { status = request.status || status; };
    request.onprogress = (event) => {
      if (event.loaded > MAX_FAILURE_BYTES) cancel();
    };
    request.onloadend = () => {
      window.clearTimeout(timeout);
      signal.removeEventListener("abort", cancel);
      resolve({ status, request });
    };
    request.send();
  });
}

/** Asks until the worker answers. Null if it stays away for a minute. */
export async function awaitWorker(url: string, signal: AbortSignal): Promise<WorkerAnswer | null> {
  const until = Date.now() + OUTAGE_MS;
  for (;;) {
    const answer = await askWorker(url, signal);
    signal.throwIfAborted();
    if (!unreachable(answer.status)) return answer;
    if (Date.now() > until) return null;
    await new Promise((resolve) => window.setTimeout(resolve, OUTAGE_RETRY_MS));
    signal.throwIfAborted();
  }
}

function secondsAhead(media: HTMLMediaElement): number {
  const { buffered, currentTime } = media;
  for (let i = 0; i < buffered.length; i++) {
    if (buffered.start(i) <= currentTime && currentTime <= buffered.end(i)) return buffered.end(i) - currentTime;
  }
  return 0;
}

/** WebKit can fire "playing" again as a growing playlist finishes, yet
 * stay on the opening frame with a full buffer. Seek within that frame
 * once, only after the clock has actually failed to advance. */
export function watchNativeHlsStart(media: HTMLMediaElement, signal: AbortSignal) {
  const src = media.src;
  let timer: number | undefined;
  let recovered = false;
  const cancel = () => window.clearTimeout(timer);
  media.addEventListener("playing", () => {
    cancel();
    if (recovered || media.currentTime >= 0.001) return;
    timer = window.setTimeout(() => {
      if (media.src !== src || media.paused || media.ended || media.error || media.seeking || media.playbackRate <= 0) return;
      if (media.currentTime >= 0.001 || media.readyState < media.HAVE_FUTURE_DATA || secondsAhead(media) < 0.001) return;
      recovered = true;
      media.currentTime = 0.001;
    }, STALL_CHECK_MS);
  }, { signal });
  for (const event of ["pause", "seeking", "waiting", "ended", "error"]) media.addEventListener(event, cancel, { signal });
  signal.addEventListener("abort", cancel, { once: true });
}

interface QuietPlayer {
  media: HTMLMediaElement;
  durationMs: number;
  signal: AbortSignal;
  /** Also check a seek made while paused. Reopening a file costs nothing, unlike a conversion. */
  pausedSeeks?: boolean;
  /** Asks the worker why. `starved` counts the checks in a row that found nothing left to play. */
  check: (starved: number) => void;
}

/**
 * Notices a browser player that lost its stream without an error. WebKit plays out its buffer and
 * freezes, or never finishes a seek. All it reports is `stalled` or `waiting`, which a slow
 * connection and a finished download also cause. So this checks only a seek, or a buffer that is
 * nearly gone short of the end. Never while paused, unless `pausedSeeks`: reopening would start a
 * conversion nobody is watching.
 */
export function watchQuietPlayer({ media, durationMs, signal, pausedSeeks = false, check }: QuietPlayer): void {
  let watch: number | undefined;
  let starved = 0;
  const stop = () => {
    window.clearInterval(watch);
    watch = undefined;
    starved = 0;
  };
  const start = () => {
    watch ??= window.setInterval(() => {
      if (media.paused && !(pausedSeeks && media.seeking)) return;
      const ahead = media.seeking ? 0 : secondsAhead(media);
      const complete = durationMs > 0 && mediaPositionMs(media) + ahead * 1000 > durationMs - EARLY_END_MS;
      if (!media.seeking && (ahead >= LOW_BUFFER_S || complete)) return;
      starved = ahead < 0.5 ? starved + 1 : 0;
      if (media.paused && starved > PAUSED_SEEK_CHECKS) return stop();
      check(starved);
    }, STALL_CHECK_MS);
  };
  for (const event of ["stalled", "waiting", "seeking"]) media.addEventListener(event, start, { signal });
  for (const event of ["progress", "seeked", "playing"]) media.addEventListener(event, stop, { signal });
  signal.addEventListener("abort", stop, { once: true });
  // After a long pause the player keeps its buffer and says nothing about a lost stream. A seek
  // then drops its clock to zero. Ask as playback resumes, without holding it up.
  let pausedSince: number | null = Date.now();
  media.addEventListener("pause", () => { pausedSince = Date.now(); }, { signal });
  const checkAfterPause = () => {
    if (pausedSince === null) return;
    const paused = Date.now() - pausedSince;
    pausedSince = media.paused ? Date.now() : null;
    if (paused > LONG_PAUSE_MS) check(0);
  };
  media.addEventListener("play", checkAfterPause, { signal });
  media.addEventListener("seeking", checkAfterPause, { signal });
}

interface WorkerFile {
  media: HTMLMediaElement;
  url: string;
  durationMs: number;
  signal: AbortSignal;
  /** Opens the file again where playback is. False if that is no use. */
  resume: () => boolean;
  /** The worker stopped answering, or playback went on again without reopening the file. */
  onOutage: (away: boolean) => void;
  fail: (message: string) => void;
  /** The file itself can't be played. */
  onMediaError: () => void;
}

/** Keeps a file the worker sends playing when its link runs out, the worker restarts or the network drops. */
export function watchWorkerFile({ media, url, durationMs, signal, resume, onOutage, fail, onMediaError }: WorkerFile): void {
  let outage: number | null = null;
  const lost = () => {
    if (outage === null) onOutage(true);
    outage ??= Date.now();
    return Date.now() - outage > OUTAGE_MS;
  };
  media.addEventListener("playing", () => {
    if (outage !== null) onOutage(false);
    outage = null;
  }, { signal });
  const settle = (status: number, broken: boolean) => {
    if (status === 403) fail("You no longer have access to this file.");
    else if (status === 404) fail("This file is no longer available.");
    else if ((broken || cleared(status)) && !resume()) fail(CONNECTION_LOST);
  };
  media.addEventListener("error", () => {
    const { error } = media;
    if (!error || error.code === MediaError.MEDIA_ERR_ABORTED) return;
    void askWorker(url, signal).then(async (first) => {
      signal.throwIfAborted();
      if (unreachable(first.status)) lost();
      const answer = unreachable(first.status) ? await awaitWorker(url, signal) : first;
      if (!answer) fail(CONNECTION_LOST);
      else if (answer === first && answer.status < 400 && error.code !== MediaError.MEDIA_ERR_NETWORK) onMediaError();
      else settle(answer.status, true);
    }).catch(() => undefined);
  }, { once: true, signal });
  let asking = false;
  const check = (starved: number, method: "GET" | "HEAD" = "GET") => {
    if (asking || media.error) return;
    asking = true;
    void askWorker(url, signal, method).then(({ status }) => {
      asking = false;
      if (signal.aborted || media.error) return;
      if (!unreachable(status)) settle(status, starved >= STARVED_CHECKS);
      else if (starved && lost()) fail(CONNECTION_LOST);
    });
  };
  // WebKit can retry a denied range thousands of times without an error
  // event. Check the same link alongside a seek outside the buffer. HEAD
  // reads no media and the seek never waits for it.
  media.addEventListener("seeking", () => {
    if (media.played.length && !secondsAhead(media)) check(0, "HEAD");
  }, { signal });
  watchQuietPlayer({ media, durationMs, signal, pausedSeeks: true, check });
}
