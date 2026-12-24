import { useCallback, useEffect, useEffectEvent, useRef, useState } from "react";
import { Bookmark, List as ListIcon, NotebookPen, Search, Type } from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto } from "@prism/api-client";
import { cfiSpineStep, type EpubChapter, type EpubTocEntry } from "@prism/player";
import { Button, IconButton, Sheet, cn } from "@prism/ui";
import { useAnnotations, type HighlightColor } from "../../../../lib/useAnnotations";
import { AnnotationsPanel } from "../AnnotationsPanel";
import { NOTES_PANEL, ReaderBar, ReaderFooter } from "../ReaderChrome";
import { SelectionToolbar } from "../SelectionToolbar";
import { ChapterArticle } from "./ChapterArticle";
import { FixedPage } from "./FixedPage";
import {
  AppearanceBar,
  FONT_CLASSES,
  SearchPanel,
  THEME_BAR_TINT,
  THEME_CLASSES,
  TocPanel,
  type Appearance,
} from "./EpubPanels";
import { useEpubBook } from "./useEpubBook";
import { useEpubSelection } from "./useEpubSelection";

type Panel = "toc" | "search" | null;

function findFragmentElement(root: HTMLElement, fragment: string): HTMLElement | null {
  const escaped = typeof CSS !== "undefined" && typeof CSS.escape === "function"
    ? CSS.escape(fragment)
    : fragment.replace(/["\\]/g, "\\$&");
  return (
    root.querySelector<HTMLElement>(`[id="${escaped}"]`) ??
    root.querySelector<HTMLElement>(`[name="${escaped}"]`)
  );
}

/** EPUB reader: continuous surface, progressive edge blur on both bars, fragment-aware TOC, and CFI highlights. */
export function EpubReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  const { parsed, chapterIdx, setChapterIdx, delivery, error, chapter } = useEpubBook(book);
  const annotations = useAnnotations(book.id);
  const { selection, capture, captureFrame, clear, dismiss } = useEpubSelection();
  const [panel, setPanel] = useState<Panel>(null);
  const [showAppearance, setShowAppearance] = useState(false);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const [look, setLook] = useState<Appearance>({ theme: "dark", font: "serif", size: 18, layout: "paginated" });

  // Track which single TOC row is active (vital when many TOC entries point to `#fragment` anchors
  // inside one spine document) and any pending fragment scroll target.
  const [activeTocIdx, setActiveTocIdx] = useState<number>(0);
  const [scrollTarget, setScrollTarget] = useState<{ chapterIdx: number; fragment: string | null } | null>(null);
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const [area, setArea] = useState({ width: 0, height: 0 });
  const scrolling = look.layout === "scroll";
  const [edgeState, setEdgeState] = useState({ top: false, bottom: false });

  const updateEdgeState = useCallback(() => {
    const el = viewportRef.current;
    if (!el) return;
    const top = el.scrollTop > 4;
    const bottom = el.scrollTop + el.clientHeight < el.scrollHeight - 4;
    setEdgeState((prev) => (prev.top === top && prev.bottom === bottom ? prev : { top, bottom }));
  }, []);

  // Keep activeTocIdx aligned when chapterIdx changes via Previous/Next or initial load.
  useEffect(() => {
    if (!parsed) return;
    setActiveTocIdx((prev) => {
      if (parsed.toc[prev]?.chapterIndex === chapterIdx) return prev;
      const firstMatch = parsed.toc.findIndex((t) => t.chapterIndex === chapterIdx);
      return firstMatch >= 0 ? firstMatch : prev;
    });
  }, [parsed, chapterIdx]);

  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const { width, height } = entry.contentRect;
      setArea({ width, height });
    });
    observer.observe(viewportRef.current!);
    return () => observer.disconnect();
  }, []);

  // A navigation command moves the viewport. Passing a chapter while scrolling only
  // updates the current location, without pulling the reader back to the heading.
  const scrollToChapter = useEffectEvent(() => {
    const el = viewportRef.current;
    if (!el) return;
    const spine = el.querySelector<HTMLElement>(`[data-spine-step="${(chapterIdx + 1) * 2}"]`);
    const fragment = scrollTarget?.chapterIdx === chapterIdx ? scrollTarget.fragment : null;
    const anchor = spine && fragment ? findFragmentElement(spine, fragment) : null;
    const target = anchor ?? (scrolling ? spine : null);
    const top = target ? el.scrollTop + target.getBoundingClientRect().top - el.getBoundingClientRect().top - 104 : 0;
    el.scrollTo({ top: Math.max(0, top), behavior: "auto" });
    updateEdgeState();
  });

  useEffect(() => {
    if (!parsed) return;
    const frame = window.requestAnimationFrame(scrollToChapter);
    return () => window.cancelAnimationFrame(frame);
  }, [scrollTarget, scrolling, parsed]);

  // Measure overflow for the progressive edge blur whenever layout, chapter, or viewport size changes.
  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    updateEdgeState();
    const ro = new ResizeObserver(updateEdgeState);
    ro.observe(el);
    return () => ro.disconnect();
  }, [chapterIdx, parsed, look, panel, showAnnotations, area, updateEdgeState]);

  const handleViewportScroll = () => {
    if (selection) dismiss();
    updateEdgeState();
    // If multiple TOC entries share this spine document via `#fragment` anchors, track whichever
    // heading has most recently crossed the top of the viewport.
    const el = viewportRef.current;
    if (!el || !parsed) return;
    if (scrolling) {
      const line = el.getBoundingClientRect().top + 120;
      const items = el.querySelectorAll<HTMLElement>("[data-spine-step]");
      const atEnd = el.scrollTop > 0 && el.scrollTop + el.clientHeight >= el.scrollHeight - 1;
      const visible = atEnd ? items[items.length - 1] :
        Array.from(items).find(item => item.getBoundingClientRect().bottom > line);
      const index = Number(visible?.dataset.spineStep) / 2 - 1;
      if (parsed.chapters[index] && index !== chapterIdx) {
        setChapterIdx(index);
        return;
      }
    }
    const entriesInChapter = parsed.toc
      .map((entry, idx) => ({ entry, idx }))
      .filter(({ entry }) => entry.chapterIndex === chapterIdx && entry.fragment);
    if (entriesInChapter.length < 2) return;
    const elTop = el.getBoundingClientRect().top + 120;
    let bestIdx = entriesInChapter[0]!.idx;
    for (const { entry, idx } of entriesInChapter) {
      const node = findFragmentElement(el, entry.fragment!);
      if (node && node.getBoundingClientRect().top <= elTop) {
        bestIdx = idx;
      }
    }
    setActiveTocIdx((prev) => (prev === bestIdx ? prev : bestIdx));
  };

  const spine = chapter ? cfiSpineStep(chapter.cfi) : null;
  const chapterBookmark = annotations.annotations.find(
    (a) => a.kind === "bookmark" && a.locator.type === "epub_cfi" && cfiSpineStep(a.locator.cfi_range) === spine,
  );
  const togglePanel = (p: Exclude<Panel, null>) => setPanel((cur) => (cur === p ? null : p));

  const goToChapter = (idx: number, fragment: string | null = null, tocIndex?: number) => {
    clear();
    setChapterIdx(idx);
    if (tocIndex !== undefined) setActiveTocIdx(tocIndex);
    setScrollTarget({ chapterIdx: idx, fragment });
    // Close the drawer on phones where it overlays the text; keep it open on wide screens.
    if (typeof window !== "undefined" && window.innerWidth < 640) {
      setPanel(null);
    }
  };

  const goToToc = (entry: EpubTocEntry, tocIndex: number) => {
    goToChapter(entry.chapterIndex, entry.fragment ?? null, tocIndex);
  };

  const navigateInternalHref = (href: string, source: number) => {
    if (!parsed) return;
    const [rawPath, rawFrag] = href.split("#");
    const decode = (part: string) => {
      try { return decodeURIComponent(part); } catch { return part; }
    };
    const fragment = rawFrag ? decode(rawFrag) : null;
    if (!rawPath) {
      goToChapter(source, fragment);
      return;
    }
    const clean = decode(rawPath).replace(/^(\.\.\/)+/, "").replace(/^\.\//, "");
    const targetIdx = parsed.chapters.findIndex(
      (c) => c.href === clean || c.href.endsWith(`/${clean}`) || c.href.toLowerCase().endsWith(clean.toLowerCase()),
    );
    if (targetIdx >= 0) {
      const tocMatch = parsed.toc.findIndex((t) => t.chapterIndex === targetIdx && (t.fragment ?? null) === fragment);
      goToChapter(targetIdx, fragment, tocMatch >= 0 ? tocMatch : undefined);
    }
  };

  const saveHighlight = async (color: HighlightColor, withNote: boolean) => {
    if (!selection) return;
    const created = await annotations.create({
      kind: "highlight",
      locator: { type: "epub_cfi", cfi_range: selection.cfi },
      chapter_title: selection.chapterTitle || null,
      selected_text: selection.text,
      note_markdown: null,
      color,
    });
    if (!created) {
      setShowAnnotations(true);
      return;
    }
    clear();
    if (withNote) {
      setShowAnnotations(true);
      setEditId(created.id);
    }
  };

  const toggleBookmark = async () => {
    if (!chapter) return;
    if (chapterBookmark) {
      await annotations.remove(chapterBookmark);
      return;
    }
    await annotations.create({
      kind: "bookmark",
      locator: { type: "epub_cfi", cfi_range: chapter.cfi },
      chapter_title: chapter.title,
      selected_text: null,
      note_markdown: null,
      color: null,
    });
  };

  const jumpTo = (a: AnnotationDto) => {
    if (!parsed || a.locator.type !== "epub_cfi") return;
    const target = cfiSpineStep(a.locator.cfi_range);
    const idx = parsed.chapters.findIndex((c) => cfiSpineStep(c.cfi) === target);
    if (idx >= 0) goToChapter(idx);
    window.setTimeout(() => {
      document.querySelector(`[data-testid="epub-highlight-${a.id}"] > div`)?.scrollIntoView({ block: "center", behavior: "smooth" });
    }, 80);
  };

  const layoutKey = `${look.size}-${look.font}-${look.layout}`;
  const renderChapter = (ch: EpubChapter) => {
    const navigate = (href: string) => navigateInternalHref(href, ch.index);
    if (ch.page) {
      const scale = Math.min(area.width / ch.page.width, scrolling ? Infinity : area.height / ch.page.height);
      return (
        <FixedPage key={ch.index} chapter={ch} page={ch.page} scale={scale} annotations={annotations.annotations}
          onNavigateHref={navigate} onCapture={captureFrame} />
      );
    }
    return (
      <div key={ch.index} className="mx-auto max-w-2xl leading-relaxed" style={{ fontSize: look.size }}>
        <ChapterArticle
          chapter={ch}
          annotations={annotations.annotations}
          layoutKey={layoutKey}
          className={scrolling ? "max-w-none" : "space-y-4 leading-relaxed"}
          onNavigateHref={navigate}
        />
      </div>
    );
  };
  const count = annotations.annotations.length;
  const surfaceClass = THEME_CLASSES[look.theme];
  const barTint = THEME_BAR_TINT[look.theme];
  const activeTitle = parsed?.toc[activeTocIdx]?.title ?? chapter?.title ?? null;

  return (
    <Sheet className={surfaceClass} data-testid="epub-reader-modal">
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <ReaderBar
          title={book.title}
          delivery={delivery}
          deliveryTestId="epub-delivery-badge"
          floating
          overhang={edgeState.top}
          tint={barTint}
          leading={<IconButton icon={ListIcon} label="Contents" active={panel === "toc"} onClick={() => togglePanel("toc")} data-testid="epub-toc-btn" />}
          onClose={onClose}
          closeTestId="close-epub-btn"
        >
          <IconButton
            icon={Bookmark}
            label={chapterBookmark ? "Remove chapter bookmark" : "Bookmark this chapter"}
            active={Boolean(chapterBookmark)}
            className={chapterBookmark ? "[&_svg]:fill-current" : undefined}
            onClick={() => void toggleBookmark()}
            data-testid="epub-bookmark-btn"
            data-bookmarked={chapterBookmark ? "true" : "false"}
          />
          <Button
            size="icon"
            variant="ghost"
            className={cn("h-9 w-auto min-w-9 px-2", showAnnotations && "text-primary")}
            aria-label="Notes & highlights"
            aria-pressed={showAnnotations}
            title="Notes & highlights"
            onClick={() => setShowAnnotations(!showAnnotations)}
            data-testid="epub-annotations-btn"
          >
            <NotebookPen className="h-4 w-4" />
            {count > 0 && (
              <span className="ml-0.5 text-[10px] tabular-nums" data-testid="epub-annotation-count">
                {count}
              </span>
            )}
          </Button>
          <IconButton icon={Search} label="Search in book" active={panel === "search"} onClick={() => togglePanel("search")} data-testid="epub-search-btn" />
          <IconButton icon={Type} label="Appearance" active={showAppearance} onClick={() => setShowAppearance(!showAppearance)} data-testid="epub-typography-btn" />
        </ReaderBar>

        {showAppearance && <AppearanceBar value={look} onChange={setLook} />}

        {/* Phones: the drawer slides over the page, which dims behind it and closes it on a tap. */}
        {(panel === "toc" || panel === "search") && parsed && (
          <button
            type="button"
            aria-label="Close panel"
            className="absolute inset-0 z-[9] bg-black/40 backdrop-blur-[2px] prism-fade-in sm:hidden"
            onClick={() => setPanel(null)}
            data-testid="epub-panel-scrim"
          />
        )}
        {panel === "toc" && parsed && (
          <TocPanel book={parsed} activeTocIndex={activeTocIdx} surfaceClass={surfaceClass} onGo={goToToc} />
        )}
        {panel === "search" && parsed && (
          <SearchPanel book={parsed} surfaceClass={surfaceClass} onGo={(idx) => goToChapter(idx)} />
        )}

        <div
          ref={viewportRef}
          className={cn("min-w-0 flex-1 overflow-y-auto px-6 pb-24 pt-24 md:px-10", FONT_CLASSES[look.font],
            !scrolling && chapter?.page && "flex items-center justify-center")}
          data-testid="epub-content-viewport"
          onMouseUp={capture}
          onKeyUp={capture}
          onTouchEnd={capture}
          onScroll={handleViewportScroll}
        >
          {error ? (
            <div
              className="mx-auto mt-10 max-w-lg space-y-2 rounded-xl bg-danger-box p-5 text-sm text-danger"
              role="alert"
              data-testid="epub-error"
            >
              <p className="font-semibold">Unable to open this EPUB</p>
              <p className="opacity-90">{error}</p>
            </div>
          ) : !parsed ? (
            <div className="pt-16 text-center text-sm opacity-60">Loading…</div>
          ) : scrolling ? (
            <div className="space-y-10">{parsed.chapters.map(renderChapter)}</div>
          ) : chapter ? renderChapter(chapter) : null}
        </div>

        {showAnnotations && (
          <AnnotationsPanel
            key={`${annotations.owner}:${book.id}`}
            title={book.title}
            author={book.author_or_artist}
            api={annotations}
            onJump={jumpTo}
            onClose={() => setShowAnnotations(false)}
            editId={editId}
            onEditDone={() => setEditId(null)}
            className={cn(NOTES_PANEL, "pt-12 pb-12")}
          />
        )}

        {parsed && (
          <ReaderFooter
            unit="Chapter"
            floating
            overhang={edgeState.bottom}
            tint={barTint}
            canPrev={chapterIdx > 0}
            canNext={chapterIdx + 1 < parsed.chapters.length}
            onPrev={() => goToChapter(Math.max(0, chapterIdx - 1))}
            onNext={() => goToChapter(Math.min(parsed.chapters.length - 1, chapterIdx + 1))}
            testIdPrefix="epub"
            indicatorTestId="epub-chapter-indicator"
          >
            Chapter {chapterIdx + 1} of {parsed.chapters.length}
            {activeTitle ? ` — ${activeTitle}` : ""}
          </ReaderFooter>
        )}
      </div>

      {selection && (
        <SelectionToolbar
          x={selection.x}
          y={selection.y}
          testIdPrefix="epub"
          onHighlight={(c) => void saveHighlight(c, false)}
          onNote={() => void saveHighlight("yellow", true)}
        />
      )}
    </Sheet>
  );
}
