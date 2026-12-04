import { useState } from "react";
import { Bookmark, List as ListIcon, NotebookPen, Search, Type } from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto } from "@prism/api-client";
import { cfiSpineStep } from "@prism/player";
import { Button, IconButton, Sheet, cn } from "@prism/ui";
import { useAnnotations, type HighlightColor } from "../../../../lib/useAnnotations";
import { AnnotationsPanel } from "../AnnotationsPanel";
import { NOTES_PANEL, ReaderBar, ReaderFooter } from "../ReaderChrome";
import { SelectionToolbar } from "../SelectionToolbar";
import { ChapterArticle } from "./ChapterArticle";
import { AppearanceBar, FONT_CLASSES, SearchPanel, THEME_CLASSES, TocPanel, type Appearance } from "./EpubPanels";
import { useEpubBook } from "./useEpubBook";
import { useEpubSelection } from "./useEpubSelection";

type Panel = "toc" | "search" | null;

/** EPUB reader: chapters rendered from the parsed archive, highlights by CFI, bookmarks per chapter. */
export function EpubReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  const { parsed, chapterIdx, setChapterIdx, delivery, error, chapter } = useEpubBook(book);
  const annotations = useAnnotations(book.id);
  const { selection, capture, clear, dismiss } = useEpubSelection();
  const [panel, setPanel] = useState<Panel>(null);
  const [showAppearance, setShowAppearance] = useState(false);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const [look, setLook] = useState<Appearance>({ theme: "dark", font: "serif", size: 18, layout: "paginated" });

  const spine = chapter ? cfiSpineStep(chapter.cfi) : null;
  const chapterBookmark = annotations.annotations.find(
    (a) => a.kind === "bookmark" && a.locator.type === "epub_cfi" && cfiSpineStep(a.locator.cfi_range) === spine,
  );
  const togglePanel = (p: Exclude<Panel, null>) => setPanel((cur) => (cur === p ? null : p));
  const goTo = (idx: number) => {
    setChapterIdx(idx);
    setPanel(null);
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
    clear();
    if (withNote) {
      setShowAnnotations(true);
      setEditId(created.id);
    }
  };

  const toggleBookmark = async () => {
    if (!chapter) return;
    if (chapterBookmark) {
      await annotations.remove(chapterBookmark.id);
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

  return (
    <Sheet data-testid="epub-reader-modal">
      <ReaderBar
        title={book.title}
        delivery={delivery}
        deliveryTestId="epub-delivery-badge"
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

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        {panel === "toc" && parsed && <TocPanel book={parsed} current={chapterIdx} onGo={goTo} />}
        {panel === "search" && parsed && <SearchPanel book={parsed} onGo={goTo} />}

        <div
          className={cn("flex-1 overflow-y-auto p-6 md:p-10", THEME_CLASSES[look.theme], FONT_CLASSES[look.font])}
          data-testid="epub-content-viewport"
          onMouseUp={capture}
          onKeyUp={capture}
          onTouchEnd={capture}
          onScroll={() => selection && dismiss()}
        >
          {error ? (
            <div className="mx-auto max-w-lg rounded-lg bg-destructive/15 p-4 text-sm text-destructive" role="alert">
              {error}
            </div>
          ) : !parsed ? (
            <div className="pt-16 text-center text-sm opacity-60">Loading…</div>
          ) : look.layout === "scroll" ? (
            <div className="mx-auto max-w-2xl space-y-10 leading-relaxed" style={{ fontSize: `${look.size}px` }}>
              {parsed.chapters.map((ch) => (
                <ChapterArticle key={ch.index} chapter={ch} annotations={annotations.annotations} layoutKey={layoutKey} className="prose prose-invert max-w-none" />
              ))}
            </div>
          ) : chapter ? (
            <div className="mx-auto max-w-2xl" style={{ fontSize: `${look.size}px` }}>
              <ChapterArticle key={chapter.index} chapter={chapter} annotations={annotations.annotations} layoutKey={layoutKey} className="space-y-4 leading-relaxed" />
            </div>
          ) : null}
        </div>

        {showAnnotations && (
          <AnnotationsPanel
            title={book.title}
            author={book.author_or_artist}
            api={annotations}
            onJump={jumpTo}
            onClose={() => setShowAnnotations(false)}
            editId={editId}
            onEditDone={() => setEditId(null)}
            className={NOTES_PANEL}
          />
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

      {parsed && (
        <ReaderFooter
          unit="Chapter"
          canPrev={chapterIdx > 0}
          canNext={chapterIdx + 1 < parsed.chapters.length}
          onPrev={() => setChapterIdx((i) => Math.max(0, i - 1))}
          onNext={() => setChapterIdx((i) => Math.min(parsed.chapters.length - 1, i + 1))}
          testIdPrefix="epub"
          indicatorTestId="epub-chapter-indicator"
        >
          Chapter {chapterIdx + 1} of {parsed.chapters.length}
          {chapter ? ` — ${chapter.title}` : ""}
        </ReaderFooter>
      )}
    </Sheet>
  );
}
