import { useCallback, useEffect, useMemo, useRef } from "react";
import { prismClient } from "./store";

const FLUSH_MS = 30_000;
const MAX_REPORT_MS = 15 * 60_000;

/**
 * Logs visible reading time, pages turned and completion to the worker (reading goals + stats).
 * Reports merge server-side into one session; flushes every 30 s and when the reader closes.
 */
export function useReadingSession(itemId: string | null) {
  const pending = useRef({ ms: 0, pages: 0, completed: false });
  const lastTick = useRef<number>(performance.now());

  const flush = useCallback(() => {
    const p = pending.current;
    if (!itemId || (p.ms < 1000 && p.pages === 0 && !p.completed)) return;
    pending.current = { ms: 0, pages: 0, completed: false };
    void prismClient
      .recordReadingSession({
        item_id: itemId,
        played_ms: Math.min(MAX_REPORT_MS, Math.round(p.ms)),
        pages_read: Math.min(500, p.pages),
        completed: p.completed,
      })
      .catch(() => undefined);
  }, [itemId]);

  useEffect(() => {
    if (!itemId) return;
    lastTick.current = performance.now();
    const tick = window.setInterval(() => {
      const now = performance.now();
      if (document.visibilityState === "visible") pending.current.ms += Math.min(5_000, now - lastTick.current);
      lastTick.current = now;
    }, 1000);
    const flusher = window.setInterval(flush, FLUSH_MS);
    return () => {
      window.clearInterval(tick);
      window.clearInterval(flusher);
      pending.current.ms += Math.min(5_000, performance.now() - lastTick.current);
      flush();
    };
  }, [itemId, flush]);

  const addPages = useCallback((n: number) => {
    if (n > 0) pending.current.pages += n;
  }, []);
  const markCompleted = useCallback(() => {
    pending.current.completed = true;
  }, []);
  // Readers depend on this in effects that load pages. A new object each render would rerun them.
  return useMemo(() => ({ addPages, markCompleted, flush }), [addPages, markCompleted, flush]);
}
