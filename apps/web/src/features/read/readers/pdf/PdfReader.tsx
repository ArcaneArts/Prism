import { useState } from "react";
import { Bookmark, CircleAlert, Columns2, Moon, NotebookPen, ZoomIn, ZoomOut } from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto } from "@prism/api-client";
import { Button, IconButton, Sheet, cn } from "@prism/ui";
import { useAnnotations, type HighlightColor } from "../../../../lib/useAnnotations";
import { AnnotationsPanel } from "../AnnotationsPanel";
import { NOTES_PANEL, ReaderBar, ReaderFooter } from "../ReaderChrome";
import { SelectionToolbar } from "../SelectionToolbar";
import { PdfPageView } from "./PdfPageView";
import { usePdfDocument } from "./usePdfDocument";
import { usePdfPosition } from "./usePdfPosition";
import { usePdfSelection } from "./usePdfSelection";

const zoom = (s: number, by: number) => Math.min(3.0, Math.max(0.6, Math.round((s + by) * 10) / 10));

/** PDF reader: pdf.js pages with a real text layer, highlights as normalized rects, page bookmarks. */
export function PdfReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  // Phones start near fit-to-width (a Letter page is 612pt wide); wider screens at 125%.
  const [scale, setScale] = useState(() => (window.innerWidth < 640 ? 0.6 : 1.25));
  const [spread, setSpread] = useState(false);
  const [invert, setInvert] = useState(false);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const { doc, pageNumber, setPageNumber, numPages, delivery, rangeStats, error, pageFailed, retry } = usePdfDocument(book, spread);
  const { pane, pages, jumpTo: jumpToPosition } = usePdfPosition(book, pageNumber, numPages);
  const annotations = useAnnotations(book.id);
  const { selection, capture, clear, dismiss } = usePdfSelection();

  const pageBookmark = annotations.annotations.find(
    (a) => a.kind === "bookmark" && a.locator.type === "pdf_page" && a.locator.page_number === pageNumber,
  );

  const saveHighlight = async (color: HighlightColor, withNote: boolean) => {
    if (!selection) return;
    const created = await annotations.create({
      kind: "highlight",
      locator: { type: "pdf_page", page_number: selection.page, rects: selection.rects },
      chapter_title: null,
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
    if (pageBookmark) {
      await annotations.remove(pageBookmark);
      return;
    }
    await annotations.create({
      kind: "bookmark",
      locator: { type: "pdf_page", page_number: pageNumber, rects: [] },
      chapter_title: null,
      selected_text: null,
      note_markdown: null,
      color: null,
    });
  };

  const jumpTo = (a: AnnotationDto) => {
    if (a.locator.type !== "pdf_page" || !numPages) return;
    const target = Math.min(Math.max(1, a.locator.page_number), numPages);
    jumpToPosition(target, a.locator.rects[0]?.y ?? 0);
    setPageNumber(target);
    if (window.matchMedia("(width < 40rem)").matches) setShowAnnotations(false);
  };

  const step = spread ? 2 : 1;

  return (
    <Sheet data-testid="pdf-reader-modal">
      <ReaderBar title={book.title} delivery={delivery} deliveryTestId="pdf-delivery-badge" note={rangeStats} onClose={onClose} closeTestId="close-pdf-btn">
        <IconButton icon={ZoomOut} label="Zoom out" onClick={() => setScale((s) => zoom(s, -0.2))} />
        <span className="hidden w-12 text-center text-xs tabular-nums sm:inline">{Math.round(scale * 100)}%</span>
        <IconButton icon={ZoomIn} label="Zoom in" onClick={() => setScale((s) => zoom(s, 0.2))} />
        <IconButton icon={Columns2} label="Two pages" active={spread} className="hidden sm:inline-flex" onClick={() => setSpread(!spread)} />
        <IconButton
          icon={Bookmark}
          label={pageBookmark ? "Remove page bookmark" : "Bookmark this page"}
          active={Boolean(pageBookmark)}
          className={pageBookmark ? "[&_svg]:fill-current" : undefined}
          onClick={() => void toggleBookmark()}
          data-testid="pdf-bookmark-btn"
          data-bookmarked={pageBookmark ? "true" : "false"}
        />
        <IconButton
          icon={NotebookPen}
          label="Notes & highlights"
          active={showAnnotations}
          onClick={() => setShowAnnotations(!showAnnotations)}
          data-testid="pdf-annotations-btn"
        />
        <IconButton icon={Moon} label="Invert colors" active={invert} onClick={() => setInvert(!invert)} />
      </ReaderBar>

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <div
          ref={pane}
          className="flex flex-1 items-start overflow-auto bg-muted p-3 [overflow-anchor:none] sm:p-6"
          onMouseUp={capture}
          onKeyUp={capture}
          onTouchEnd={capture}
          onScroll={() => selection && dismiss()}
        >
          {error ? (
            <div className="mx-auto mt-8 flex max-w-sm flex-col items-center gap-3 text-center text-sm text-foreground" role="alert">
              <CircleAlert className="h-6 w-6 text-destructive" aria-hidden />
              <p>{error}</p>
              <Button onClick={retry}>Retry</Button>
            </div>
          ) : !doc ? (
            <div className="mx-auto pt-16 text-sm text-muted-foreground">Loading…</div>
          ) : (
            <div ref={pages} className={cn("mx-auto flex gap-4", invert && "invert hue-rotate-180")} data-testid="pdf-canvas-container">
              <PdfPageView doc={doc} onError={pageFailed} pageNumber={pageNumber} scale={scale} annotations={annotations.annotations} canvasTestId="pdf-canvas-left" />
              {spread && pageNumber + 1 <= numPages && (
                <PdfPageView doc={doc} onError={pageFailed} pageNumber={pageNumber + 1} scale={scale} annotations={annotations.annotations} />
              )}
            </div>
          )}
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
            className={NOTES_PANEL}
          />
        )}
      </div>

      {selection && (
        <SelectionToolbar
          x={selection.x}
          y={selection.y}
          testIdPrefix="pdf"
          onHighlight={(c) => void saveHighlight(c, false)}
          onNote={() => void saveHighlight("yellow", true)}
        />
      )}

      {numPages > 0 && (
        <ReaderFooter
          unit="Page"
          canPrev={pageNumber > 1}
          canNext={pageNumber < numPages}
          onPrev={() => setPageNumber((p) => Math.max(1, p - step))}
          onNext={() => setPageNumber((p) => Math.min(numPages, p + step))}
          testIdPrefix="pdf"
          indicatorTestId="pdf-page-indicator"
        >
          Page {pageNumber} of {numPages}
        </ReaderFooter>
      )}
    </Sheet>
  );
}
