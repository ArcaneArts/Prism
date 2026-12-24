import { useEffectEvent, useLayoutEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { cfiSpineStep, pointFor, resolveCfiRange, serializeCfiPoint, type ParsedEpubBook } from "@prism/player";
import { progressOwner, saveProgress } from "../../../../lib/progressSync";
import { prismClient } from "../../../../lib/store";
import { pageOffset } from "../pageOffset";

export function findFragmentElement(root: HTMLElement, fragment: string): HTMLElement | null {
  const escaped = typeof CSS !== "undefined" && typeof CSS.escape === "function"
    ? CSS.escape(fragment)
    : fragment.replace(/["\\]/g, "\\$&");
  return (
    root.querySelector<HTMLElement>(`[id="${escaped}"]`) ??
    root.querySelector<HTMLElement>(`[name="${escaped}"]`)
  );
}

// Leave the same space as the 96px top padding, just below the floating bar.
const INSET = 96;
type Jump = { chapterIdx: number; fragment: string | null };
type Position = { index: number; cfi: string; offset: number };

function visibleText(root: HTMLElement, line: number) {
  const x = root.getBoundingClientRect().left + 4;
  const caret = document.caretPositionFromPoint?.(x, line);
  const range = !caret && document.caretRangeFromPoint?.(x, line);
  const node = caret?.offsetNode ?? (range && range.startContainer);
  const offset = caret?.offset ?? (range && range.startOffset);
  if (!node || node.nodeType !== Node.TEXT_NODE || !root.contains(node) || typeof offset !== "number") return;
  return serializeCfiPoint(Number(root.dataset.spineStep), pointFor(root, node, offset));
}

function textTop(root: HTMLElement, cfi: string) {
  const point = resolveCfiRange(root, cfi);
  if (!point) return;
  const range = document.createRange();
  range.setStart(point.startNode as Node, point.startOffset);
  range.collapse(true);
  return range.getClientRects()[0]?.top;
}

/** Use the first visible line's CFI across reflow. Image-only content can use the page fraction. */
export function useEpubPosition(
  book: MediaItemSummaryDto, parsed: ParsedEpubBook | null, scrolling: boolean, jump: Jump | null,
  chapterIdx: number, setChapterIdx: (index: number) => void,
) {
  const pane = useRef<HTMLDivElement>(null);
  const saved = useRef(book.progress?.ebook_locator);
  const position = useRef<Position | null>(null);
  const previousJump = useRef<Jump | null>(null);
  const qc = useQueryClient();
  const openingChapter = useEffectEvent(() => chapterIdx);

  useLayoutEffect(() => {
    const el = pane.current;
    if (!el || !parsed) return;
    const owner = progressOwner();
    const scope = prismClient.profileSignal;
    const chapters = parsed.chapters;
    const total = chapters.length;
    const navigate = jump && jump !== previousJump.current;
    previousJump.current = jump;

    let timer: number | undefined;
    let changedAt: string | undefined;
    const flush = () => {
      window.clearTimeout(timer);
      const loc = position.current;
      if (!loc || !changedAt || scope.aborted || owner !== progressOwner()) return;
      saveProgress(book.id, {
        position_ms: 0,
        percent_complete: (loc.index + 1) / total,
        playback_rate: 1,
        completed: loc.index + 1 >= total,
        selected_audio_stream: null,
        selected_subtitle_stream: null,
        client_updated_at: changedAt,
        ebook_locator: {
          cfi: loc.cfi, page_number: loc.index + 1, total_pages: total,
          scroll_pct: (loc.index + loc.offset) / total,
        },
      }, qc);
      changedAt = undefined;
    };

    const index = openingChapter();
    const chapter = chapters[index];
    if (!chapter) return;
    const rootAt = (i: number) => el.querySelector<HTMLElement>(`[data-spine-step="${(i + 1) * 2}"]`);
    const initial = saved.current;
    if (navigate || !position.current) {
      const resume = !navigate && initial?.cfi && cfiSpineStep(initial.cfi) === cfiSpineStep(chapter.cfi);
      position.current = {
        index, cfi: resume ? initial.cfi! : chapter.cfi,
        offset: !navigate && initial?.page_number === index + 1 ? pageOffset(initial) : 0,
      };
      if (navigate || !initial) changedAt = new Date().toISOString();
    }

    let top = 0;
    let width = 0;
    let height = 0;
    let visible = 0;
    const resized = () => width !== el.clientWidth || height !== el.scrollHeight || visible !== el.clientHeight;
    const restore = () => {
      const loc = position.current!;
      const root = rootAt(loc.index);
      const current = chapters[loc.index];
      if (!root || !current) return;
      width = el.clientWidth;
      height = el.scrollHeight;
      visible = el.clientHeight;
      const box = root.getBoundingClientRect();
      const text = loc.cfi !== current.cfi ? textTop(root, loc.cfi) : undefined;
      const y = text ?? box.top + box.height * loc.offset;
      el.scrollTop = Math.round(el.scrollTop + y - el.getBoundingClientRect().top - INSET);
      top = el.scrollTop;
    };
    const remember = (root: HTMLElement, line: number) => {
      const index = Number(root.dataset.spineStep) / 2 - 1;
      const current = chapters[index];
      if (!current) return;
      const rect = root.getBoundingClientRect();
      const offset = rect.height ? Math.max(0, Math.min(1, (line - rect.top) / rect.height)) : 0;
      const point = !current.page && offset > 0 ? visibleText(root, line + 10) : null;
      position.current = { index, cfi: point ?? current.cfi, offset };
      setChapterIdx(index);
      changedAt = new Date().toISOString();
    };

    const start = rootAt(index);
    const anchor = start && navigate && jump.fragment && findFragmentElement(start, jump.fragment);
    if (start && anchor) {
      const line = el.getBoundingClientRect().top + INSET;
      el.scrollTop += anchor.getBoundingClientRect().top - line;
      remember(start, line);
    }
    restore();
    flush();

    const scroll = () => {
      if (resized() || el.scrollTop === top) return;
      top = el.scrollTop;
      const line = el.getBoundingClientRect().top + INSET;
      const items = el.querySelectorAll<HTMLElement>("[data-spine-step]");
      const atEnd = top > 0 && top + el.clientHeight >= height - 1;
      const root = atEnd ? items[items.length - 1] :
        Array.from(items).find(item => item.getBoundingClientRect().bottom > line + 24);
      if (!root) return;
      remember(root, line);
      window.clearTimeout(timer);
      timer = window.setTimeout(flush, 300);
    };
    // The initial observer notification may arrive after a real user scroll.
    const resize = new ResizeObserver(() => {
      if (resized()) restore();
    });
    resize.observe(el);
    if (el.firstElementChild) resize.observe(el.firstElementChild);
    el.addEventListener("scroll", scroll);
    window.addEventListener("pagehide", flush);
    return () => {
      resize.disconnect();
      el.removeEventListener("scroll", scroll);
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [book.id, parsed, jump, scrolling, qc, setChapterIdx]);
  return pane;
}
