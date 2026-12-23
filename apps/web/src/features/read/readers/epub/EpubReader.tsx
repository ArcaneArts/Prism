import { useCallback, useEffect, useRef, useState } from "react";
import { Bookmark, List as ListIcon, NotebookPen, Search, Type } from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto } from "@prism/api-client";
import { cfiSpineStep, type EpubTocEntry } from "@prism/player";
import { Button, IconButton, Sheet, cn } from "@prism/ui";
import { useAnnotations, type HighlightColor } from "../../../../lib/useAnnotations";
import { AnnotationsPanel } from "../AnnotationsPanel";
import { NOTES_PANEL, ReaderBar, ReaderFooter } from "../ReaderChrome";
import { SelectionToolbar } from "../SelectionToolbar";
import { ChapterArticle } from "./ChapterArticle";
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
  const { selection, capture, clear, dismiss } = useEpubSelection();
  const [panel, setPanel] = useState<Panel>(null);
  const [showAppearance, setShowAppearance] = useState(false);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const [look, setLook] = useState<Appearance>({ theme: "dark", font: "serif", size: 18, layout: "paginated" });

  // Track which single TOC row is active (vital when many TOC entries point to `#fragment` anchors
  // inside one spine document) and any pending fragment scroll target.
  const [activeTocIdx, setActiveTocIdx] = useState<number>(0);
  const [scrollTarget, setScrollTarget] = useState<{ chapterIdx: number; fragment: string | null; nonce: number } | null>(null);
  const viewportRef = useRef<HTMLDivElement | null>(null);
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

  // Execute pending scroll (to a `#fragment` anchor or back to the top of a newly selected chapter).
  useEffect(() => {
    const el = viewportRef.current;
    if (!el || !parsed) return;
    const frame = window.requestAnimationFrame(() => {
      if (scrollTarget && scrollTarget.fragment) {
        const target = findFragmentElement(el, scrollTarget.fragment);
        if (target) {
          const elRect = el.getBoundingClientRect();
          const tRect = target.getBoundingClientRect();
          // Leave room for the floating top bar plus its progressive blur fade so the heading is sharp.
          el.scrollTo({ top: Math.max(0, el.scrollTop + (tRect.top - elRect.top) - 104), behavior: "auto" });
          updateEdgeState();
          return;
        }
      }
      if (look.layout === "scroll" && scrollTarget) {
        const spineNode = el.querySelector<HTMLElement>(`[data-spine-step="${(scrollTarget.chapterIdx + 1) * 2}"]`);
        if (spineNode) {
          const elRect = el.getBoundingClientRect();
          const sRect = spineNode.getBoundingClientRect();
          el.scrollTo({ top: Math.max(0, el.scrollTop + (sRect.top - elRect.top) - 104), behavior: "auto" });
          updateEdgeState();
          return;
        }
      }
      el.scrollTo({ top: 0, behavior: "auto" });
      updateEdgeState();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [chapterIdx, scrollTarget, look.layout, parsed, updateEdgeState]);

  // Measure overflow for the progressive edge blur whenever layout, chapter, or viewport size changes.
  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    updateEdgeState();
    const ro = new ResizeObserver(updateEdgeState);
    ro.observe(el);
    return () => ro.disconnect();
  }, [chapterIdx, parsed, look, panel, showAnnotations, updateEdgeState]);

  const handleViewportScroll = () => {
    if (selection) dismiss();
    updateEdgeState();
    // If multiple TOC entries share this spine document via `#fragment` anchors, track whichever
    // heading has most recently crossed the top of the viewport.
    const el = viewportRef.current;
    if (!el || !parsed) return;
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
    setChapterIdx(idx);
    if (tocIndex !== undefined) setActiveTocIdx(tocIndex);
    setScrollTarget({ chapterIdx: idx, fragment, nonce: Date.now() });
    // Close the drawer on phones where it overlays the text; keep it open on wide screens.
    if (typeof window !== "undefined" && window.innerWidth < 640) {
      setPanel(null);
    }
  };

  const goToToc = (entry: EpubTocEntry, tocIndex: number) => {
    goToChapter(entry.chapterIndex, entry.fragment ?? null, tocIndex);
  };

  const navigateInternalHref = (href: string) => {
    if (!parsed) return;
    const [rawPath, rawFrag] = href.split("#");
    const fragment = rawFrag ? decodeURIComponent(rawFrag) : null;
    if (!rawPath) {
      goToChapter(chapterIdx, fragment);
      return;
    }
    const clean = decodeURIComponent(rawPath).replace(/^(\.\.\/)+/, "").replace(/^\.\//, "");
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
    if (idx >= 0) setChapterIdx(idx);
    window.setTimeout(() => {
      document.querySelector(`[data-testid="epub-highlight-${a.id}"] > div`)?.scrollIntoView({ block: "center", behavior: "smooth" });
    }, 80);
  };

  const layoutKey = `${look.size}-${look.font}-${look.layout}`;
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
          className={cn("flex-1 overflow-y-auto px-6 pb-24 pt-24 md:px-10", FONT_CLASSES[look.font])}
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
          ) : look.layout === "scroll" ? (
            <div className="mx-auto max-w-2xl space-y-10 leading-relaxed" style={{ fontSize: `${look.size}px` }}>
              {parsed.chapters.map((ch) => (
                <ChapterArticle
                  key={ch.index}
                  chapter={ch}
                  annotations={annotations.annotations}
                  layoutKey={layoutKey}
                  className="max-w-none"
                  onNavigateHref={navigateInternalHref}
                />
              ))}
            </div>
          ) : chapter ? (
            <div className="mx-auto max-w-2xl" style={{ fontSize: `${look.size}px` }}>
              <ChapterArticle
                key={chapter.index}
                chapter={chapter}
                annotations={annotations.annotations}
                layoutKey={layoutKey}
                className="space-y-4 leading-relaxed"
                onNavigateHref={navigateInternalHref}
              />
            </div>
          ) : null}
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
