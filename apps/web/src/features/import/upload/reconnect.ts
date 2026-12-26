import { PrismApiError } from "@prism/api-client";

const RETRY_DELAYS_MS = [1_000, 2_000, 4_000, 8_000, 16_000];
const MAX_DELAY_MS = 30_000;
/** About eight minutes. A worker that answers 500 for longer has a fault that waiting won't fix. */
const MAX_FAULTS = 20;
const TICK_MS = 500;

function temporary(error: unknown): boolean {
  // Browsers report a lost connection as a TypeError. A reply cut off halfway is a SyntaxError.
  if (error instanceof TypeError || error instanceof SyntaxError) return true;
  if (!(error instanceof PrismApiError)) return false;
  // The relay refuses devices until a restarted worker is linked to it again.
  if (error.code === "relay_auth_failed") return true;
  // A 401 is left over when the login couldn't be refreshed. A login that ended clears the queue.
  if ([401, 408, 425, 429].includes(error.status)) return true;
  return error.status >= 500 && error.status !== 501 && error.status !== 507;
}

/** Tells a connection, worker or storage that is away for now from an answer only the user can act on. */
export function retryPolicy() {
  let failures = 0;
  let faults = 0;
  return {
    /** How long to wait before the next try, or null if another try won't help. */
    delayAfter(error: unknown): number | null {
      const fault = error instanceof PrismApiError && (error.status === 500 || error.status === 401);
      faults = fault ? faults + 1 : 0;
      if (faults > MAX_FAULTS || !temporary(error)) {
        failures = faults = 0;
        return null;
      }
      return RETRY_DELAYS_MS[failures++] ?? MAX_DELAY_MS;
    },
    /** The browser is online again or the page woke, so the next failures start with short waits. */
    restart: () => {
      failures = 0;
    },
  };
}

/**
 * Resolves to false after `delayMs`, or to true at once when the browser is back online or the
 * page wakes. Ends early when one of `signals` aborts.
 */
export function waitToRetry(delayMs: number, signals: AbortSignal[]): Promise<boolean> {
  return new Promise((resolve) => {
    const due = Date.now() + delayMs;
    const listeners = new AbortController();
    const { signal } = listeners;
    const finish = (woken: boolean) => {
      window.clearInterval(tick);
      listeners.abort();
      resolve(woken);
    };
    // A long timer pauses while a laptop sleeps. Watching the clock retries right after it wakes.
    const tick = window.setInterval(() => {
      if (Date.now() >= due) finish(false);
    }, TICK_MS);
    window.addEventListener("online", () => finish(true), { signal });
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") finish(true);
    }, { signal });
    for (const stop of signals) stop.addEventListener("abort", () => finish(false), { signal });
    if (signals.some((stop) => stop.aborted)) finish(false);
  });
}
