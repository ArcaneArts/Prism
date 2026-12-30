import { memo, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import type { MediaItemSummaryDto, MovieBrowseResponse } from "@prism/api-client";
import { cn, type PosterCardProps } from "@prism/ui";
import { useDetailStore } from "../../lib/detailStore";
import { artUrl } from "../detail/parts";

interface Layout {
  columns: number;
  pitch: number;
  gap: number;
  top: number;
  height: number;
}

// Include the artwork observer's 480px lead on both sides. Move one row at a time.
export function rowWindow({ top, height, pitch, columns }: Layout, scrollY: number, rows: number) {
  const spare = Math.ceil(480 / pitch);
  // At the top, some of the screen is occupied by the header and filters.
  const row = Math.min(rows - 1, Math.floor((Math.max(0, scrollY) - top) / pitch));
  const end = Math.max(Math.ceil(18 / columns), row + Math.ceil(height / pitch) + 1 + spare);
  return { start: Math.max(0, row - spare), end: Math.min(rows, end) };
}

function useGridWindow(count: number) {
  const ref = useRef<HTMLDivElement>(null);
  // The same first batch as the entrance CSS, until layout tells us the real viewport.
  const [range, setRange] = useState({ columns: 3, pitch: 0, gap: 0, start: 0, end: 6, pin: -1, stagger: true });
  useLayoutEffect(() => {
    const grid = ref.current!;
    let layout: Layout | undefined;
    let current = range;
    function update(sync: boolean) {
      if (!layout || useDetailStore.getState().stack.length) return;
      const { columns, pitch, gap } = layout;
      const { start, end } = rowWindow(layout, window.scrollY, Math.ceil(count / columns));
      if (start === current.start && end === current.end && columns === current.columns &&
          pitch === current.pitch && gap === current.gap) return;

      // A card can own a portaled dialog after its menu closes and focus leaves the grid.
      // Keep the owner's row (or the keyboard focus row) without filling the gap to it.
      const active = grid.querySelector('[data-watch-dialog-owner], [aria-haspopup="menu"][aria-expanded="true"]')
        ?? (grid.contains(document.activeElement) ? document.activeElement : null);
      const position = active?.closest("[aria-posinset]")?.getAttribute("aria-posinset");
      const pin = position ? Math.floor((Number(position) - 1) / columns) : -1;
      current = { columns, pitch, gap, start, end, pin, stagger: current.stagger && start === 0 };
      // A scrollbar jump can land beyond the entire overscan. Commit before this frame paints.
      if (sync) flushSync(() => setRange(current));
      else setRange(current);
    }
    function measure(sync: boolean) {
      const rect = grid.getBoundingClientRect();
      if (!rect.width) {
        // A detail page hides the root. Retain both spacers and the exact mounted cards.
        layout = undefined;
        return;
      }
      const style = getComputedStyle(grid);
      const columns = style.gridTemplateColumns.split(" ").length;
      const gap = parseFloat(style.rowGap) || 0;
      const width = (rect.width - (columns - 1) * gap) / columns;
      layout = { columns, pitch: width * 1.5 + gap, gap, top: rect.top + window.scrollY, height: window.innerHeight };
      update(sync);
    }
    const resize = () => measure(true);
    const scroll = () => update(true);
    function tab(event: KeyboardEvent) {
      // After scrolling away from the focused row, put its neighbours back before
      // the browser chooses the next (or previous) native tab stop.
      const { pin, start, end } = current;
      if (event.key !== "Tab" || pin < 0 || (pin >= start && pin < end)) return;
      if (event.target instanceof HTMLElement) event.target.scrollIntoView({ block: "nearest" });
      scroll();
    }
    measure(false);
    // Changing a spacer can resize both observed boxes. Let React commit outside
    // the observer delivery loop. Native resize and scroll still update synchronously.
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(() => measure(false)) : null;
    observer?.observe(grid);
    observer?.observe(document.body); // e.g. a library selector appearing above the grid
    grid.addEventListener("keydown", tab);
    window.addEventListener("resize", resize);
    window.addEventListener("scroll", scroll, { passive: true });
    return () => {
      observer?.disconnect();
      grid.removeEventListener("keydown", tab);
      window.removeEventListener("resize", resize);
      window.removeEventListener("scroll", scroll);
    };
  }, [count]);
  return { ref, ...range };
}

type Card = (item: MediaItemSummaryDto, gridArt?: PosterCardProps["gridArt"]) => ReactNode;

// Keep overlapping rows out of the poster, preview and collection render paths.
const Title = memo(function Title({ item, page, index, card }: {
  item: MediaItemSummaryDto;
  page?: MovieBrowseResponse;
  index: number;
  card: Card;
}) {
  if (!page) return card(item);
  const preview = item.poster_artifact_id ? page.poster_previews?.[item.poster_artifact_id] : undefined;
  return card(item, {
    thumbnail: artUrl(preview?.thumbnail_artifact_id) ?? undefined,
    previewJpeg: preview?.preview_jpeg,
    eager: index < 12,
  });
});

type GridProps = {
  testid?: string;
  card: Card;
  children?: ReactNode;
} & ({ pages: MovieBrowseResponse[]; items?: never } | { items: MediaItemSummaryDto[]; pages?: never });

/** Native document scroll. Each run of omitted rows occupies one full-width grid track. */
export function Grid({ testid, pages, items, card, children }: GridProps) {
  const count = items ? items.length : pages.reduce((sum, page) => sum + page.items.length, 0);
  const { ref, columns, pitch, gap, start, end, pin, stagger } = useGridWindow(count);
  const rows = Math.ceil(count / columns);
  const contents: ReactNode[] = [];
  let cursor = 0;
  let pageIndex = 0;
  let offset = 0;

  function skip(to: number) {
    if (to <= cursor) return;
    // The grid supplies the gap after this track, including before MorePages.
    contents.push(<div key={`gap-${cursor}`} aria-hidden="true" className="col-span-full" style={{ height: (to - cursor) * pitch - gap }} />);
    cursor = to;
  }
  function show(from: number, until: number) {
    skip(from);
    for (let i = from * columns; i < Math.min(count, until * columns); i++) {
      // Walk page boundaries, never flatten or copy the loaded titles.
      while (pages && i >= offset + pages[pageIndex]!.items.length) {
        offset += pages[pageIndex]!.items.length;
        pageIndex++;
      }
      const page = pages?.[pageIndex];
      const item = items ? items[i]! : page!.items[i - offset]!;
      contents.push(
        <div key={item.id} role="listitem" aria-posinset={i + 1} aria-setsize={count} className="min-w-0">
          <Title item={item} index={i} page={page} card={card} />
        </div>,
      );
    }
    cursor = until;
  }
  if (pin >= 0 && pin < start && pin < rows) show(pin, pin + 1);
  show(Math.min(start, rows), Math.min(end, rows));
  if (pin >= end && pin < rows) show(pin, pin + 1);
  skip(rows);

  return (
    <div
      ref={ref}
      role="list"
      data-watch-grid=""
      data-testid={testid}
      className={cn("grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6", stagger && "prism-stagger")}
    >
      {contents}
      {children}
    </div>
  );
}
