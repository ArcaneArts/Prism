import { PrismApiError, type PlaybackSessionResponse, type RenewedPlaybackDto } from "@prism/api-client";
import { MIN_RENEW_MARGIN_MS, STORAGE_IDLE_MS, renewAt, renewingFetch } from "@prism/player";
import { errorText } from "@prism/ui";
import type { PlaybackPoint } from "../features/cast/airplay";
import { prismClient } from "./store";

/** A playing S3-direct link, and how to put a renewed one in its place. */
interface RenewableLink {
  session: Pick<PlaybackSessionResponse, "session_id" | "expires_at">;
  signal: AbortSignal;
  media?: HTMLMediaElement;
  onFailed: (message: string) => void;
  /** The worker restarted and no longer knows this session. Opens a new one where playback is. */
  reopen: () => boolean;
  /** Swaps the renewed link in (the element's source, or mpv's file) where playback is. */
  apply: (renewed: RenewedPlaybackDto) => Promise<void>;
}

const RETRY_DELAYS_MS = [1_000, 2_000, 4_000];

function retryable(error: unknown): boolean {
  if (error instanceof PrismApiError) return error.status === 408 || error.status === 429 || error.status >= 500;
  return error instanceof TypeError || (error instanceof DOMException && error.name === "TimeoutError");
}

/**
 * Keeps a signed S3 link working for as long as it plays: renewed a little before it expires,
 * and, when the timer couldn't run (a long pause, a sleeping laptop, a hidden tab), before
 * playback goes on: on play, when the page shows again, or when the old link fails mid-stream.
 * `media` is the element playing it, when there is one (mpv has none: its timer does the work).
 */
export function keepLinkFresh({ session, signal, media, apply, onFailed, reopen }: RenewableLink) {
  if (!session.expires_at || signal.aborted) return;
  let dueAt = renewAt({ expiresAt: session.expires_at, issuedAt: Date.now() });
  let timer: number | undefined;
  let state: "scheduled" | "renewing" | "backoff" | "failed" = "scheduled";
  let retries = 0;
  let resume = false;
  let recoveryStart: number | null = null;
  let idle: number | undefined;
  const stopWaiting = () => {
    window.clearTimeout(idle);
    idle = undefined;
  };

  const fail = (message: string) => {
    stopWaiting();
    window.clearTimeout(timer);
    state = "failed";
    if (!signal.aborted) onFailed(message);
  };
  const schedule = (delay: number) => {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => void renew(), delay);
  };
  const renew = async () => {
    if (signal.aborted || state === "renewing" || state === "failed") return;
    window.clearTimeout(timer);
    state = "renewing";
    let renewed: RenewedPlaybackDto;
    try {
      renewed = await prismClient.renewPlaybackSession(session.session_id);
    } catch (error) {
      if (signal.aborted) return;
      const delay = RETRY_DELAYS_MS[retries];
      if (delay !== undefined && retryable(error)) {
        retries++;
        state = "backoff";
        schedule(delay);
        return;
      }
      if (error instanceof PrismApiError && error.status === 404 && reopen()) return;
      fail(`Couldn't renew the stream link: ${errorText(error)}`);
      return;
    }
    if (signal.aborted) return;
    const issuedAt = Date.now();
    const next = renewAt({ expiresAt: renewed.expires_at, issuedAt });
    dueAt = next === null ? null : Math.max(next, issuedAt + MIN_RENEW_MARGIN_MS);
    try {
      await apply(renewed);
    } catch (error) {
      fail(`Couldn't apply the renewed stream link: ${errorText(error)}`);
      return;
    }
    if (signal.aborted) return;
    if (media && recoveryStart !== null) recoveryStart = media.currentTime;
    state = "scheduled";
    retries = 0;
    if (dueAt !== null) schedule(dueAt - Date.now());
    if (resume && media) {
      resume = false;
      void media.play().catch(() => undefined);
    }
  };
  const due = () => dueAt !== null && Date.now() >= dueAt;
  const wake = () => {
    if (state === "scheduled" && due()) void renew();
  };

  // Playing on after the link ran out: hold playback until the new one is in.
  media?.addEventListener("play", () => {
    if (state === "failed" || !due()) return;
    resume = true;
    media.pause();
    wake();
  }, { signal });
  const recover = () => {
    stopWaiting();
    if (!media || signal.aborted || state === "failed") return;
    if (state === "scheduled" && recoveryStart !== null) {
      fail("The renewed link couldn't load this file.");
      return;
    }
    recoveryStart = media.currentTime;
    if (state === "scheduled") void renew();
  };
  media?.addEventListener("error", () => {
    if (media.error && media.error.code !== MediaError.MEDIA_ERR_ABORTED) recover();
  }, { signal });
  if (media) {
    // A stalled GET may never raise a media error. Watch for missing data
    // only while loading a requested frame, not during a pause or buffered play.
    const waiting = () => !media.error && !media.ended &&
      !("webkitCurrentPlaybackTargetIsWireless" in media && media.webkitCurrentPlaybackTargetIsWireless) &&
      (media.seeking || (media.readyState < media.HAVE_FUTURE_DATA &&
        (!media.paused || (media.autoplay && media.readyState === media.HAVE_NOTHING))));
    const monitor = (event: Event) => {
      if (state === "failed" || !waiting()) return stopWaiting();
      if (event.type === "progress" || event.type === "loadedmetadata" || event.type === "loadeddata") stopWaiting();
      idle ??= window.setTimeout(() => {
        idle = undefined;
        if (waiting()) recover();
      }, STORAGE_IDLE_MS);
    };
    for (const event of ["loadstart", "play", "waiting", "seeking", "progress", "loadedmetadata",
      "loadeddata", "seeked", "playing", "canplay", "pause", "ended"]) {
      media.addEventListener(event, monitor, { signal });
    }
    signal.addEventListener("abort", stopWaiting, { once: true });
  }
  media?.addEventListener("timeupdate", () => {
    if (recoveryStart === null || state !== "scheduled" || media.error || media.paused || media.seeking) return;
    if (media.readyState >= media.HAVE_CURRENT_DATA && media.currentTime > recoveryStart) recoveryStart = null;
  }, { signal });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") wake();
  }, { signal });

  signal.addEventListener("abort", () => window.clearTimeout(timer), { once: true });
  if (dueAt !== null) schedule(dueAt - Date.now());
}

/**
 * Points a media element at a new URL for the same file without losing its place: the position,
 * speed and whether it was playing carry over.
 */
export function swapMediaSource(el: HTMLMediaElement, url: string, signal: AbortSignal, lastGood: PlaybackPoint): void {
  signal.throwIfAborted();
  // Before metadata, an autoplaying video still reports paused and may have no clock.
  const useSaved = el.error || el.readyState === el.HAVE_NOTHING;
  const at = useSaved ? lastGood.positionMs / 1000 : el.currentTime;
  const rate = useSaved ? lastGood.rate : el.playbackRate;
  const wasPlaying = useSaved ? !lastGood.paused : !el.paused && !el.ended;
  el.src = url;
  if (at > 0) el.currentTime = at;
  el.playbackRate = rate;
  if (wasPlaying) void el.play().catch(() => undefined);
  else el.pause();
}

/** The fetch a reader reads a session's file with. Renews a signed S3 link or the worker's token as it goes stale. */
export function readerFetch(
  sess: Pick<PlaybackSessionResponse, "delivery" | "session_id" | "media_file_id" | "stream_url" | "expires_at">,
  onDenied?: (message: string) => void,
): typeof fetch {
  if (sess.delivery !== "s3_direct") return (_url, init) => prismClient.fetchWorkerFile(sess, init);
  return renewingFetch(sess.stream_url, sess.expires_at, async () => {
    try {
      return await prismClient.renewPlaybackSession(sess.session_id);
    } catch (error) {
      if (error instanceof PrismApiError && [401, 403, 404].includes(error.status)) {
        onDenied?.(`Couldn't renew the stream link: ${errorText(error)}`);
      }
      throw error;
    }
  });
}
