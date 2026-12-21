import type { PlaybackSessionResponse, RenewedPlaybackDto } from "@prism/api-client";
import { linkNeedsRenewal, msUntilRenewal, renewingFetch, type ExpiringLink } from "@prism/player";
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

/**
 * Keeps a signed S3 link working for as long as it plays: renewed a little before it expires,
 * and, when the timer couldn't run (a long pause, a sleeping laptop, a hidden tab), before
 * playback goes on: on play, when the page shows again, or when the old link fails mid-stream.
 * `media` is the element playing it, when there is one (mpv has none: its timer does the work).
 */
export function keepLinkFresh({ session, signal, media, apply, onFailed }: RenewableLink) {
  if (!session.expires_at || signal.aborted) return;
  let expiry: ExpiringLink = { expiresAt: session.expires_at, issuedAt: Date.now() };
  let timer: number | undefined;
  let inflight: Promise<boolean> | null = null;

  const schedule = () => {
    window.clearTimeout(timer);
    const ms = msUntilRenewal(expiry, Date.now());
    if (ms !== null) timer = window.setTimeout(() => void renew(), ms);
  };
  const renew = (): Promise<boolean> => {
    inflight ??= (async () => {
      try {
        const renewed = await prismClient.renewPlaybackSession(session.session_id);
        if (signal.aborted) return false;
        // Fresh before the swap, so the swap's own play doesn't ask again.
        expiry = { expiresAt: renewed.expires_at, issuedAt: Date.now() };
        await apply(renewed);
        return !signal.aborted;
      } catch (err) {
        if (!signal.aborted) onFailed(errorText(err));
        return false;
      } finally {
        inflight = null;
        if (!signal.aborted) schedule();
      }
    })();
    return inflight;
  };
  const due = () => linkNeedsRenewal(expiry, Date.now());

  // Playing on after the link ran out: hold playback until the new one is in.
  media?.addEventListener("play", () => {
    if (!due()) return;
    media.pause();
    void renew().then((ok) => {
      if (ok && !signal.aborted) void media.play().catch(() => undefined);
    });
  }, { signal });
  media?.addEventListener("error", () => {
    if (due()) void renew();
  }, { signal });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && due()) void renew();
  }, { signal });

  signal.addEventListener("abort", () => window.clearTimeout(timer), { once: true });
  schedule();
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
