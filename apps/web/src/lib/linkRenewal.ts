import { PrismApiError, type PlaybackSessionResponse, type RenewedPlaybackDto } from "@prism/api-client";
import { MIN_RENEW_MARGIN_MS, renewAt, renewingFetch } from "@prism/player";
import { errorText } from "@prism/ui";
import { prismClient } from "./store";

/** A playing S3-direct link, and how to put a renewed one in its place. */
interface RenewableLink {
  session: Pick<PlaybackSessionResponse, "session_id" | "expires_at">;
  signal: AbortSignal;
  media?: HTMLMediaElement;
  onFailed: (message: string) => void;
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
export function keepLinkFresh({ session, signal, media, apply, onFailed }: RenewableLink) {
  if (!session.expires_at || signal.aborted) return;
  let dueAt = renewAt({ expiresAt: session.expires_at, issuedAt: Date.now() });
  let timer: number | undefined;
  let state: "scheduled" | "renewing" | "backoff" | "failed" = "scheduled";
  let retries = 0;
  let resume = false;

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
      state = "failed";
      onFailed(errorText(error));
      return;
    }
    if (signal.aborted) return;
    const issuedAt = Date.now();
    const next = renewAt({ expiresAt: renewed.expires_at, issuedAt });
    dueAt = next === null ? null : Math.max(next, issuedAt + MIN_RENEW_MARGIN_MS);
    try {
      await apply(renewed);
    } catch (error) {
      state = "failed";
      if (!signal.aborted) onFailed(errorText(error));
      return;
    }
    if (signal.aborted) return;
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
  media?.addEventListener("error", wake, { signal });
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
export function swapMediaSource(el: HTMLMediaElement, url: string, signal: AbortSignal): void {
  signal.throwIfAborted();
  const at = el.currentTime;
  const rate = el.playbackRate;
  const wasPlaying = !el.paused && !el.ended;
  el.src = url;
  if (at > 0) el.currentTime = at;
  el.playbackRate = rate;
  if (wasPlaying) void el.play().catch(() => undefined);
  else el.pause();
}

/** The fetch a reader reads a session's signed S3 link with, renewing the link as it goes stale. */
export function readerFetch(sess: { session_id: string; stream_url: string; expires_at?: string | null }): typeof fetch {
  return renewingFetch(sess.stream_url, sess.expires_at, () => prismClient.renewPlaybackSession(sess.session_id));
}
