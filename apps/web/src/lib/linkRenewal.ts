import { useEffect, useRef } from "react";
import type { RenewedPlaybackDto } from "@prism/api-client";
import { linkNeedsRenewal, msUntilRenewal, renewingFetch, type ExpiringLink } from "@prism/player";
import { errorText } from "@prism/ui";
import { prismClient } from "./store";

/** A playing S3-direct link, and how to put a renewed one in its place. */
export interface RenewableLink {
  sessionId: string;
  expiresAt: string | null;
  /** Swaps the renewed link in (the element's source, or mpv's file) where playback is. */
  apply: (renewed: RenewedPlaybackDto) => Promise<void>;
}

/**
 * Keeps a signed S3 link working for as long as it plays: renewed a little before it expires,
 * and, when the timer couldn't run (a long pause, a sleeping laptop, a hidden tab), before
 * playback goes on: on play, when the page shows again, or when the old link fails mid-stream.
 * `media` is the element playing it, when there is one (mpv has none: its timer does the work).
 */
export function useLinkRenewal(
  link: RenewableLink | null,
  media: HTMLMediaElement | null,
  onFailed?: (message: string) => void,
) {
  const linkRef = useRef(link);
  linkRef.current = link;
  const failedRef = useRef(onFailed);
  failedRef.current = onFailed;
  const sessionId = link?.sessionId ?? null;
  const expiresAt = link?.expiresAt ?? null;

  useEffect(() => {
    if (!sessionId || !expiresAt) return;
    let expiry: ExpiringLink = { expiresAt, issuedAt: Date.now() };
    let timer: number | undefined;
    let inflight: Promise<boolean> | null = null;
    let stopped = false;

    const schedule = () => {
      window.clearTimeout(timer);
      const ms = msUntilRenewal(expiry, Date.now());
      if (ms !== null) timer = window.setTimeout(() => void renew(), ms);
    };
    const renew = (): Promise<boolean> => {
      inflight ??= (async () => {
        try {
          const renewed = await prismClient.renewPlaybackSession(sessionId);
          if (stopped) return false;
          // Fresh before the swap, so the swap's own play doesn't ask again.
          expiry = { expiresAt: renewed.expires_at, issuedAt: Date.now() };
          await linkRef.current?.apply(renewed);
          return true;
        } catch (err) {
          if (!stopped) failedRef.current?.(errorText(err));
          return false;
        } finally {
          inflight = null;
          if (!stopped) schedule();
        }
      })();
      return inflight;
    };
    const due = () => linkNeedsRenewal(expiry, Date.now());

    // Playing on after the link ran out: hold playback until the new one is in.
    const onPlay = () => {
      if (!media || !due()) return;
      media.pause();
      void renew().then((ok) => {
        if (ok) void media.play().catch(() => undefined);
      });
    };
    // The old link failed mid-stream (it expired while the timer was asleep): renew and go on.
    const onError = () => {
      if (!media || !due()) return;
      const wasPlaying = !media.paused;
      void renew().then((ok) => {
        if (ok && wasPlaying) void media.play().catch(() => undefined);
      });
    };
    const onVisible = () => {
      if (document.visibilityState === "visible" && due()) void renew();
    };

    schedule();
    media?.addEventListener("play", onPlay);
    media?.addEventListener("error", onError);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      stopped = true;
      window.clearTimeout(timer);
      media?.removeEventListener("play", onPlay);
      media?.removeEventListener("error", onError);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [sessionId, expiresAt, media]);
}

/**
 * Points a media element at a new URL for the same file without losing its place: the position,
 * speed and whether it was playing carry over.
 */
export async function swapMediaSource(el: HTMLMediaElement, url: string): Promise<void> {
  const at = el.currentTime;
  const rate = el.playbackRate;
  const wasPlaying = !el.paused && !el.ended;
  await new Promise<void>((resolve) => {
    const done = () => {
      el.removeEventListener("loadedmetadata", done);
      el.removeEventListener("error", done);
      resolve();
    };
    el.addEventListener("loadedmetadata", done);
    el.addEventListener("error", done);
    el.src = url;
  });
  el.currentTime = at;
  el.playbackRate = rate;
  if (wasPlaying) await el.play().catch(() => undefined);
}

/** The fetch a reader reads a session's signed S3 link with, renewing the link as it goes stale. */
export function readerFetch(sess: { session_id: string; stream_url: string; expires_at?: string | null }): typeof fetch {
  return renewingFetch(sess.stream_url, sess.expires_at, () => prismClient.renewPlaybackSession(sess.session_id));
}
