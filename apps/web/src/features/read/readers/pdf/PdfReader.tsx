import { useEffect, useRef, useState } from "react";
import { Bookmark, ChevronUp, CircleAlert, Columns2, Moon, NotebookPen } from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto } from "@prism/api-client";
import { Button, IconButton, Sheet, cn } from "@prism/ui";
import { useMediaQuery } from "../../../../lib/navigation";
import { useAnnotations, type HighlightColor } from "../../../../lib/useAnnotations";
import { AnnotationsPanel } from "../AnnotationsPanel";
import { NOTES_PANEL, ReaderBar, ReaderFooter } from "../ReaderChrome";
import { SelectionToolbar } from "../SelectionToolbar";
import { PdfContents } from "./PdfContents";
import { PdfPageView } from "./PdfPageView";
import { usePdfDocument } from "./usePdfDocument";
import { usePdfPosition } from "./usePdfPosition";
import { usePdfSelection } from "./usePdfSelection";
import { PdfZoomControls } from "./PdfZoomControls";
import { PAGE_GAP, usePdfLayout } from "./usePdfLayout";

/** PDF reader: pdf.js pages with a real text layer, highlights as normalized rects, page bookmarks. */
export function PdfReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  const [contents, setContents] = useState(false);
  const pageButton = useRef<HTMLButtonElement>(null);
  const closeContents = () => {
    setContents(false);
    pageButton.current?.focus();
  };
  const [twoPages, setTwoPages] = useState(false);
  const wide = useMediaQuery("(width >= 40rem)");
  const spread = wide && twoPages;
  const [invert, setInvert] = useState(false);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const { doc, pageNumber, setPageNumber, numPages, delivery, rangeStats, error, pageFailed, retry } = usePdfDocument(book, spread);
  // A storage retry should open the page, not reissue a failed preview batch.
  useEffect(() => { if (!doc) setContents(false); }, [doc]);
  const count = spread && pageNumber < numPages ? 2 : 1;
  const { pane, pages, jumpTo: jumpToPosition } = usePdfPosition(book, pageNumber, numPages, count);
  const { zoom, setZoom, scale, visible } = usePdfLayout(pane, doc, pageNumber, count, pageFailed);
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
        <PdfZoomControls zoom={zoom} scale={scale} onChange={setZoom} />
        <IconButton icon={Columns2} label="Two pages" active={spread} className="hidden sm:inline-flex" onClick={() => setTwoPages(!twoPages)} />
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
            <div ref={pages} className={cn("mx-auto flex items-start", invert && "invert hue-rotate-180")}
              style={{ gap: PAGE_GAP }} data-testid="pdf-canvas-container">
              {scale !== null && visible.map((page, index) => (
                <PdfPageView key={page.pageNumber} page={page} onError={pageFailed} scale={scale}
                  annotations={annotations.annotations} canvasTestId={index === 0 ? "pdf-canvas-left" : undefined} />
              ))}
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

      {contents && doc && (
        <PdfContents doc={doc} page={pageNumber} onClose={closeContents} onGo={(target, offset) => {
          jumpToPosition(target, offset);
          setPageNumber(target);
          closeContents();
        }} />
      )}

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
          canNext={pageNumber + count <= numPages}
          onPrev={() => setPageNumber((p) => Math.max(1, p - step))}
          onNext={() => setPageNumber((p) => Math.min(numPages, p + step))}
          testIdPrefix="pdf"
          indicatorTestId="pdf-page-indicator"
        >
          <Button ref={pageButton} variant="ghost" size="sm" className="max-w-full gap-1 px-2"
            aria-label="Go to page or section" aria-haspopup="dialog" aria-expanded={contents}
            onClick={() => { clear(); setContents(true); }}>
            {count === 2 ? `Pages ${pageNumber}–${pageNumber + 1}` : `Page ${pageNumber}`} of {numPages}
            <ChevronUp className="size-3" />
          </Button>
        </ReaderFooter>
      )}
    </Sheet>
  );
}
