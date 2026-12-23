import { useLayoutEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { EbookLocatorDto, MediaItemSummaryDto } from "@prism/api-client";
import { progressOwner, saveProgress } from "../../../../lib/progressSync";
import { prismClient } from "../../../../lib/store";

/** scroll_pct counts whole pages before this one plus the visible offset into it.
 * Earlier readers always stored the page's end. Treat that as the top, even after f32 rounding. */
export function pageOffset(locator: EbookLocatorDto | null | undefined): number {
  const { page_number: page, total_pages: total, scroll_pct: pct } = locator ?? {};
  if (!page || !total || pct == null || Math.fround(pct) === Math.fround(page / total)) return 0;
  const fraction = pct * total - (page - 1);
  return fraction > 0 && fraction < 1 ? fraction : 0;
}

export function usePdfPosition(book: MediaItemSummaryDto, page: number, total: number, count: number) {
  const pane = useRef<HTMLDivElement>(null);
  const pages = useRef<HTMLDivElement>(null);
  const saved = book.progress?.ebook_locator;
  const current = useRef(saved?.page_number);
  const offset = useRef(pageOffset(saved));
  const qc = useQueryClient();
  const jump = useRef<number | null>(null);

  const jumpTo = (target: number, y: number) => {
    // Start just above the highlight, or at the top for a page bookmark.
    const fraction = Math.max(0, y - 0.1);
    if (target !== page) jump.current = fraction;
    else if (pane.current && pages.current) pane.current.scrollTop = fraction * pages.current.offsetHeight;
  };

  useLayoutEffect(() => {
    const viewport = pane.current;
    const sheet = pages.current;
    if (!viewport || !sheet || !total) return;
    const owner = progressOwner();
    const scope = prismClient.profileSignal;
    const save = (at: string) => {
      if (scope.aborted || owner !== progressOwner()) return;
      saveProgress(book.id, {
        position_ms: 0,
        percent_complete: (page + count - 1) / total,
        completed: page + count - 1 >= total,
        playback_rate: 1,
        selected_audio_stream: null,
        selected_subtitle_stream: null,
        client_updated_at: at,
        ebook_locator: { cfi: null, page_number: page, total_pages: total, scroll_pct: (page - 1 + offset.current) / total },
      }, qc);
    };

    // Restoring an existing page is not a new reading action. A page turn is.
    if (current.current !== page) {
      current.current = page;
      offset.current = jump.current ?? 0;
      jump.current = null;
      viewport.scrollLeft = 0;
      save(new Date().toISOString());
    }

    // pdf.js sizes the canvas asynchronously. Reapply the same point after zoom,
    // resizing or showing the notes panel without treating layout as a user scroll.
    let top = 0;
    let height = 0;
    let visible = 0;
    const restore = () => {
      height = sheet.offsetHeight;
      visible = viewport.clientHeight;
      viewport.scrollTop = Math.round(offset.current * height);
      top = viewport.scrollTop;
    };
    restore();
    const resize = new ResizeObserver(restore);
    resize.observe(sheet);
    resize.observe(viewport);
    // Two window resizes in one frame can leave the same dimensions but a clamped offset.
    window.addEventListener("resize", restore);

    let timer: number | undefined;
    let changedAt: string | undefined;
    const flush = () => {
      window.clearTimeout(timer);
      if (changedAt) save(changedAt);
      changedAt = undefined;
    };
    const scroll = () => {
      // The browser may clamp scrollTop and dispatch scroll before the resize callback.
      if (!height || height !== sheet.offsetHeight || visible !== viewport.clientHeight) return;
      const next = Math.max(0, Math.min(viewport.scrollTop, viewport.scrollHeight - visible));
      if (next === top) return;
      top = next;
      offset.current = Math.min(1, top / height);
      changedAt = new Date().toISOString();
      window.clearTimeout(timer);
      timer = window.setTimeout(flush, 300);
    };
    viewport.addEventListener("scroll", scroll);
    window.addEventListener("pagehide", flush);
    return () => {
      resize.disconnect();
      window.removeEventListener("resize", restore);
      viewport.removeEventListener("scroll", scroll);
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [book.id, page, total, count, qc]);

  return { pane, pages, jumpTo };
}
