/**
 * Signed S3 playback links expire (two hours by default). A player renews its link a little
 * before that, and again when playback resumes after the link has run out (a long pause, a laptop
 * that slept through the timer). These are the timings; the web player does the swapping.
 */

/** The shortest and longest head start a renewal gets before its link expires. */
export const MIN_RENEW_MARGIN_MS = 3_000;
export const MAX_RENEW_MARGIN_MS = 5 * 60_000;

/** A tenth of the link's lifetime, within 3 s and 5 min: 5 min for a 2 h link, 3 s for 20 s. */
export function renewMarginMs(lifetimeMs: number): number {
  return Math.min(MAX_RENEW_MARGIN_MS, Math.max(MIN_RENEW_MARGIN_MS, Math.round(lifetimeMs / 10)));
}

export interface ExpiringLink {
  /** When the link stops working (ISO 8601), or null for one that never expires. */
  expiresAt: string | null | undefined;
  /** When the player got it (ms since the epoch), to size the head start to its lifetime. */
  issuedAt: number;
}

function expiryMs(link: ExpiringLink): number | null {
  if (!link.expiresAt) return null;
  const at = Date.parse(link.expiresAt);
  return Number.isFinite(at) ? at : null;
}

/** When to renew: the expiry less the head start (ms since the epoch), or null for never. */
export function renewAt(link: ExpiringLink): number | null {
  const expires = expiryMs(link);
  if (expires === null) return null;
  return expires - renewMarginMs(Math.max(0, expires - link.issuedAt));
}

/** How long from `now` until the link should be renewed (0 when due), or null for never. */
export function msUntilRenewal(link: ExpiringLink, now: number): number | null {
  const at = renewAt(link);
  return at === null ? null : Math.max(0, at - now);
}

/** Whether the link is due (or past due) for renewal before playing on. */
export function linkNeedsRenewal(link: ExpiringLink, now: number): boolean {
  const at = renewAt(link);
  return at !== null && now >= at;
}

/** What a renewal hands back: the new link and when it expires. */
export interface RenewedLink {
  stream_url: string;
  expires_at: string;
}

/**
 * A fetch for readers that read a file's pages from its signed link for as long as the book is
 * open (PDF and comic pages). Reads of the first link go to the newest one; a link due for
 * renewal is renewed first, and one refused (it ran out while the reader sat open) is renewed and
 * the read tried once more. Other URLs pass straight through.
 */
export function renewingFetch(
  firstUrl: string,
  expiresAt: string | null | undefined,
  renew: () => Promise<RenewedLink>,
  fetchImpl: typeof fetch = (input, init) => globalThis.fetch(input, init),
  now: () => number = Date.now,
): typeof fetch {
  let url = firstUrl;
  let link: ExpiringLink = { expiresAt, issuedAt: now() };
  let inflight: Promise<void> | null = null;
  const refresh = () =>
    (inflight ??= renew()
      .then((renewed) => {
        url = renewed.stream_url;
        link = { expiresAt: renewed.expires_at, issuedAt: now() };
      })
      .finally(() => {
        inflight = null;
      }));
  return async (input, init) => {
    if (input !== firstUrl) return fetchImpl(input, init);
    init?.signal?.throwIfAborted();
    const due = linkNeedsRenewal(link, now());
    if (due) await refresh();
    init?.signal?.throwIfAborted();
    const res = await fetchImpl(url, init);
    if (res.status !== 403 || !link.expiresAt || due || init?.signal?.aborted) return res;
    try {
      await refresh();
    } catch {
      return res;
    }
    await res.body?.cancel();
    init?.signal?.throwIfAborted();
    return fetchImpl(url, init);
  };
}
