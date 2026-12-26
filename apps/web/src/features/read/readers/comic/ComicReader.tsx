import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowLeftRight, Columns2, StretchHorizontal, StretchVertical, ZoomIn, ZoomOut } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { IconButton, Sheet, cn } from "@prism/ui";
import { ReaderBar, ReaderError, ReaderFooter, loadingText } from "../ReaderChrome";
import { comicViews, useComic } from "./useComic";

type Fit = "width" | "height";

function usePortrait() {
  const [portrait, setPortrait] = useState(() => window.innerWidth < window.innerHeight);
  useEffect(() => {
    const onResize = () => setPortrait(window.innerWidth < window.innerHeight);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return portrait;
}

const zoomBy = (z: number, by: number) => Math.min(4, Math.max(1, Math.round((z + by) * 4) / 4));

/** Comic reader: single pages or spreads, fit width or height, zoom, right-to-left for manga. */
export function ComicReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  const comic = useComic(book);
  const { manifest, page, setPage, urls, failed, load, evict, markWide, isWide, count, notePagesShown } = comic;
  const portrait = usePortrait();
  // Fit follows the window's shape until the reader picks one.
  const [fitChoice, setFit] = useState<Fit | null>(null);
  const fit: Fit = fitChoice ?? (portrait ? "width" : "height");
  const [zoom, setZoom] = useState(1);
  const [spread, setSpread] = useState(false);
  const [rtl, setRtl] = useState(false);
  const touch = useRef<{ x: number; y: number } | null>(null);
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (manifest) setRtl(manifest.reading_direction === "rtl");
  }, [manifest]);

  const views = useMemo(() => comicViews(count, spread, isWide), [count, spread, isWide]);
  const viewIndex = Math.max(
    0,
    views.findIndex((v) => v.includes(page)),
  );
  const view = views[viewIndex] ?? [];

  // Show the current view, fetch the next two and the previous one, and drop far-away pages.
  useEffect(() => {
    if (!manifest) return;
    for (const v of [viewIndex, viewIndex + 1, viewIndex + 2, viewIndex - 1]) for (const i of views[v] ?? []) load(i);
    evict(page);
    notePagesShown(views[viewIndex] ?? []);
  }, [manifest, views, viewIndex, page, load, evict, notePagesShown]);

  // A new view starts at the top (or the right edge for right-to-left).
  useEffect(() => {
    const el = scroller.current;
    if (el) el.scrollTo({ top: 0, left: rtl ? el.scrollWidth : 0 });
  }, [viewIndex, rtl]);

  const canPrev = viewIndex > 0;
  const canNext = viewIndex < views.length - 1;
  const prev = () => canPrev && setPage(views[viewIndex - 1]?.[0] ?? 0);
  const next = () => canNext && setPage(views[viewIndex + 1]?.[0] ?? page);
  // Physical sides: in right-to-left the next page is to the left.
  const left = rtl ? next : prev;
  const right = rtl ? prev : next;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLElement && e.target.closest("input, textarea, select, [contenteditable]")) return;
      if (e.key === "ArrowLeft") left();
      else if (e.key === "ArrowRight") right();
      else if (e.key === " " || e.key === "PageDown") next();
      else if (e.key === "PageUp") prev();
      else if (e.key === "Home") setPage(0);
      else if (e.key === "End") setPage(Math.max(0, count - 1));
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const onTouchEnd = (e: React.TouchEvent) => {
    const start = touch.current;
    touch.current = null;
    const t = e.changedTouches[0];
    if (!start || !t || zoom > 1) return;
    const dx = t.clientX - start.x;
    const dy = t.clientY - start.y;
    if (Math.abs(dx) < 50 || Math.abs(dx) < Math.abs(dy) * 1.5) return;
    if (dx < 0) right();
    else left();
  };

  // A tap on the outer thirds turns the page, like a paper comic.
  const onClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (zoom > 1) return;
    const box = e.currentTarget.getBoundingClientRect();
    const x = (e.clientX - box.left) / box.width;
    if (x < 0.3) left();
    else if (x > 0.7) right();
  };

  const ordered = rtl ? [...view].reverse() : view;
  const indicator =
    view.length > 1 ? `Pages ${(view[0] ?? 0) + 1}–${(view[view.length - 1] ?? 0) + 1} of ${count}` : `Page ${page + 1} of ${count}`;
  const size = fit === "width" ? { width: `${zoom * 100}%` } : { height: `${zoom * 100}%` };

  return (
    <Sheet data-testid="comic-reader-modal">
      <ReaderBar title={book.title} delivery={comic.delivery} deliveryTestId="comic-delivery-badge" note={comic.rangeStats} onClose={onClose} closeTestId="close-comic-btn">
        <IconButton icon={ZoomOut} label="Zoom out" disabled={zoom <= 1} onClick={() => setZoom((z) => zoomBy(z, -0.25))} data-testid="comic-zoom-out" />
        <span className="hidden w-12 text-center text-xs tabular-nums sm:inline" data-testid="comic-zoom">
          {Math.round(zoom * 100)}%
        </span>
        <IconButton icon={ZoomIn} label="Zoom in" disabled={zoom >= 4} onClick={() => setZoom((z) => zoomBy(z, 0.25))} data-testid="comic-zoom-in" />
        <IconButton
          icon={fit === "width" ? StretchVertical : StretchHorizontal}
          label={fit === "width" ? "Fit height" : "Fit width"}
          onClick={() => setFit(fit === "width" ? "height" : "width")}
          data-testid="comic-fit-btn"
          data-fit={fit}
        />
        <IconButton
          icon={Columns2}
          label="Two pages"
          active={spread}
          className="hidden sm:inline-flex"
          onClick={() => setSpread(!spread)}
          data-testid="comic-spread-btn"
        />
        <IconButton icon={ArrowLeftRight} label="Right to left" active={rtl} onClick={() => setRtl(!rtl)} data-testid="comic-rtl-btn" data-rtl={rtl ? "true" : "false"} />
      </ReaderBar>

      <div
        ref={scroller}
        className="flex min-h-0 flex-1 overflow-auto bg-muted"
        onTouchStart={(e) => {
          const t = e.touches[0];
          touch.current = t ? { x: t.clientX, y: t.clientY } : null;
        }}
        onTouchEnd={onTouchEnd}
        onClick={onClick}
        data-testid="comic-stage"
      >
        {comic.error ? (
          <ReaderError message={comic.error} onRetry={comic.retry} className="my-auto text-foreground" />
        ) : !manifest ? (
          <div className="m-auto text-sm text-muted-foreground">{loadingText(comic.cloudDownload)}</div>
        ) : count === 0 ? (
          <div className="m-auto text-sm text-muted-foreground">This comic has no pages.</div>
        ) : (
          <div
            className={cn("m-auto flex shrink-0 justify-center", fit === "height" && "items-center")}
            style={size}
            data-testid="comic-spread"
            data-pages={view.join(",")}
          >
            {ordered.map((i) =>
              urls[i] ? (
                <img
                  key={i}
                  src={urls[i]}
                  alt={`Page ${i + 1}`}
                  draggable={false}
                  onLoad={(e) => {
                    const img = e.currentTarget;
                    if (img.naturalWidth > img.naturalHeight * 1.1) markWide(i);
                  }}
                  className={cn("select-none object-contain", fit === "width" ? "h-auto min-w-0 flex-1" : "h-full w-auto max-w-none")}
                  style={fit === "width" ? { width: `${100 / ordered.length}%` } : undefined}
                  data-testid="comic-page"
                  data-page={i}
                />
              ) : failed[i] ? (
                // Clicks here retry. They don't also turn the page.
                <div
                  key={i}
                  className={cn("flex aspect-[2/3] items-center bg-foreground/5 px-4", fit === "width" ? "min-w-0 flex-1" : "h-full")}
                  onClick={(e) => e.stopPropagation()}
                >
                  <ReaderError message={`Couldn’t load page ${i + 1}.`} onRetry={() => load(i)} className="text-foreground" />
                </div>
              ) : (
                <div
                  key={i}
                  className={cn("animate-pulse bg-foreground/5", fit === "width" ? "aspect-[2/3] min-w-0 flex-1" : "aspect-[2/3] h-full")}
                  data-testid="comic-page-loading"
                />
              ),
            )}
          </div>
        )}
      </div>

      {count > 0 && (
        <ReaderFooter unit="Page" canPrev={canPrev} canNext={canNext} onPrev={prev} onNext={next} testIdPrefix="comic" indicatorTestId="comic-page-indicator">
          {indicator}
        </ReaderFooter>
      )}
    </Sheet>
  );
}
