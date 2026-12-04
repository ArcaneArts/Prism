import { useCallback, useEffect, useRef, useState } from "react";
import * as pdfjsLib from "pdfjs-dist/legacy/build/pdf.mjs";
import {
  Bookmark,
  ChevronLeft,
  NotebookPen,
  ChevronRight,
  Columns2,
  Moon,
  ShieldCheck,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import type { AnnotationDto, MediaItemSummaryDto, PdfRectDto } from "@prism/api-client";
import { cacheFileDecryptionKey, EncryptedS3RangeReader } from "@prism/player";
import { Badge, Button } from "@prism/ui";
import { prismClient, useAuthStore } from "../lib/store";
import { HIGHLIGHT_CSS, useAnnotations, type HighlightColor } from "../lib/useAnnotations";
import { useReadingSession } from "../lib/useReadingSession";
import { AnnotationsPanel } from "./AnnotationsPanel";
import { SelectionToolbar } from "./SelectionToolbar";

pdfjsLib.GlobalWorkerOptions.workerSrc = new URL(
  "pdfjs-dist/legacy/build/pdf.worker.min.mjs",
  import.meta.url
).toString();

interface PdfReaderModalProps {
  book: MediaItemSummaryDto;
  onClose: () => void;
}

class PrismPdfEncryptedRangeTransport extends pdfjsLib.PDFDataRangeTransport {
  constructor(private readonly reader: EncryptedS3RangeReader) {
    super(reader.plaintextLength, null);
  }

  override requestDataRange(begin: number, end: number): void {
    void this.reader
      .readRange(begin, end)
      .then((chunk) => {
        this.onDataRange(begin, chunk);
      })
      .catch((err) => {
        console.error("Encrypted S3 PDF range transport error:", err);
      });
  }
}

export function PdfReaderModal({ book, onClose }: PdfReaderModalProps) {
  const { accessToken, workerId } = useAuthStore();
  const [pdfDoc, setPdfDoc] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [pageNumber, setPageNumber] = useState<number>(
    Math.max(1, book.progress?.ebook_locator?.page_number ?? 1)
  );
  const [numPages, setNumPages] = useState<number>(0);
  const [scale, setScale] = useState<number>(1.25);
  const [twoPageSpread, setTwoPageSpread] = useState<boolean>(false);
  const [invertDark, setInvertDark] = useState<boolean>(false);
  const [deliveryLabel, setDeliveryLabel] = useState<string>("");
  const [rangeStats, setRangeStats] = useState<string>("");
  const [error, setError] = useState<string | null>(null);
  const [showAnnotations, setShowAnnotations] = useState(false);
  const [editId, setEditId] = useState<string | null>(null);
  const [selection, setSelection] = useState<{
    page: number;
    rects: PdfRectDto[];
    text: string;
    x: number;
    y: number;
  } | null>(null);
  const annotations = useAnnotations(book.id);
  const session = useReadingSession(book.id);
  const visitedPages = useRef<Set<number>>(new Set());

  useEffect(() => {
    let cancelled = false;
    let activeTask: pdfjsLib.PDFDocumentLoadingTask | null = null;

    async function loadPdf() {
      try {
        const sess = await prismClient.createPlaybackSession({
          item_id: book.id,
          media_file_id: null,
          start_position_ms: null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: {
            video_codecs: [],
            audio_codecs: [],
            containers: ["pdf"],
            supports_s3_direct_decrypt: true,
            max_bitrate_bps: null,
          },
        });
        if (cancelled) return;

        let loadingTask: pdfjsLib.PDFDocumentLoadingTask;
        let rangeReaderRef: EncryptedS3RangeReader | null = null;
        if (sess.delivery === "s3_direct" && sess.decryption) {
          if (workerId) cacheFileDecryptionKey(workerId, sess.decryption);
          setDeliveryLabel("Direct Encrypted S3 (Progressive Range)");
          const platform = window.__PRISM_PLATFORM__;
          if (platform?.resolveEncryptedStreamUrl) {
            const localUrl = await platform.resolveEncryptedStreamUrl(
              sess.stream_url,
              sess.decryption,
              "application/pdf"
            );
            loadingTask = pdfjsLib.getDocument({
              url: localUrl,
              rangeChunkSize: 65536,
              disableAutoFetch: true,
              disableStream: true,
            });
          } else {
            const rangeReader = new EncryptedS3RangeReader(sess.stream_url, sess.decryption);
            rangeReaderRef = rangeReader;
            const transport = new PrismPdfEncryptedRangeTransport(rangeReader);
            const effectiveChunkSize = Math.min(
              65536,
              Math.max(256, Math.floor(rangeReader.plaintextLength / 2))
            );
            loadingTask = pdfjsLib.getDocument({
              range: transport,
              rangeChunkSize: effectiveChunkSize,
              disableAutoFetch: true,
              disableStream: true,
            });
          }
        } else if (sess.delivery === "s3_direct") {
          setDeliveryLabel("Direct S3");
          loadingTask = pdfjsLib.getDocument({
            url: sess.stream_url,
            rangeChunkSize: 65536,
            disableAutoFetch: true,
          });
        } else {
          setDeliveryLabel("Worker Stream");
          const url = `${prismClient.absoluteUrl(sess.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          loadingTask = pdfjsLib.getDocument({
            url,
            rangeChunkSize: 65536,
            disableAutoFetch: true,
          });
        }

        activeTask = loadingTask;
        const doc = await loadingTask.promise;
        if (cancelled) {
          await loadingTask.destroy();
          return;
        }
        if (rangeReaderRef) {
          setRangeStats(`${rangeReaderRef.fetchCount} S3 range req(s)`);
        }
        setPdfDoc(doc);
        setNumPages(doc.numPages);
      } catch (err) {
        console.error("PdfReaderModal load error:", err);
        if (!cancelled) {
          setError(err instanceof Error ? err.message : "Failed to load PDF");
        }
      }
    }

    void loadPdf();
    return () => {
      cancelled = true;
      if (activeTask) void activeTask.destroy();
    };
  }, [book.id, accessToken, workerId]);

  // Reading-session accounting: each newly visited page counts once; the last page completes.
  useEffect(() => {
    if (numPages === 0) return;
    const shown = twoPageSpread ? [pageNumber, pageNumber + 1] : [pageNumber];
    const first = visitedPages.current.size === 0;
    for (const p of shown) {
      if (p > numPages || visitedPages.current.has(p)) continue;
      visitedPages.current.add(p);
      if (!first) session.addPages(1);
    }
    if (!first && shown.some((p) => p >= numPages)) session.markCompleted();
  }, [pageNumber, numPages, twoPageSpread, session]);

  // Persist page progress
  useEffect(() => {
    if (!pdfDoc || numPages === 0) return;
    const pct = pageNumber / numPages;
    void prismClient.updateProgress(book.id, {
      position_ms: 0,
      percent_complete: pct,
      playback_rate: 1.0,
      completed: pageNumber >= numPages,
      selected_audio_stream: null,
      selected_subtitle_stream: null,
      ebook_locator: {
        cfi: null,
        page_number: pageNumber,
        total_pages: numPages,
        scroll_pct: pct,
      },
    });
  }, [pdfDoc, pageNumber, numPages, book.id]);

  const pageBookmark = annotations.annotations.find(
    (a) => a.kind === "bookmark" && a.locator.type === "pdf_page" && a.locator.page_number === pageNumber
  );

  const captureSelection = useCallback(() => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      setSelection(null);
      return;
    }
    const range = sel.getRangeAt(0);
    const pageOf = (n: Node) =>
      (n.nodeType === Node.ELEMENT_NODE ? (n as Element) : n.parentElement)?.closest<HTMLElement>("[data-pdf-page]") ?? null;
    const pageEl = pageOf(range.startContainer);
    const text = range.toString().replace(/\s+\n/g, "\n").trim();
    if (!pageEl || pageEl !== pageOf(range.endContainer) || !text) {
      setSelection(null);
      return;
    }
    const box = pageEl.getBoundingClientRect();
    const clamp = (v: number) => Math.min(1, Math.max(0, v));
    const rects = Array.from(range.getClientRects())
      .filter((r) => r.width > 1 && r.height > 1)
      .map((r) => {
        const x = clamp((r.left - box.left) / box.width);
        const y = clamp((r.top - box.top) / box.height);
        return {
          x: Math.round(x * 10_000) / 10_000,
          y: Math.round(y * 10_000) / 10_000,
          width: Math.round(Math.min(1 - x, r.width / box.width) * 10_000) / 10_000,
          height: Math.round(Math.min(1 - y, r.height / box.height) * 10_000) / 10_000,
        };
      })
      .filter((r) => r.width > 0 && r.height > 0)
      .slice(0, 200);
    if (rects.length === 0) {
      setSelection(null);
      return;
    }
    const rect = range.getBoundingClientRect();
    setSelection({ page: Number(pageEl.dataset.pdfPage), rects, text, x: rect.left + rect.width / 2, y: rect.top });
  }, []);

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
    window.getSelection()?.removeAllRanges();
    setSelection(null);
    if (withNote) {
      setShowAnnotations(true);
      setEditId(created.id);
    }
  };

  const togglePageBookmark = async () => {
    if (pageBookmark) {
      await annotations.remove(pageBookmark.id);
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
    if (a.locator.type === "pdf_page") setPageNumber(Math.min(Math.max(1, a.locator.page_number), numPages || 1));
  };

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col bg-zinc-950 text-zinc-100 pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)]"
      data-testid="pdf-reader-modal"
    >
      <div className="flex items-center justify-between px-4 h-12 border-b border-zinc-800 bg-zinc-950 shrink-0 gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <span className="text-sm font-semibold truncate">{book.title}</span>
          {deliveryLabel && (
            <Badge
              variant={deliveryLabel.includes("Encrypted") ? "success" : "secondary"}
              data-testid="pdf-delivery-badge"
            >
              <ShieldCheck className="h-3 w-3 mr-1" />
              {deliveryLabel}
            </Badge>
          )}
          {rangeStats && (
            <span className="text-xs text-muted-foreground hidden md:inline">{rangeStats}</span>
          )}
        </div>

        <div className="flex items-center gap-1 shrink-0">
          <Button
            size="icon"
            variant="ghost"
            onClick={() => setScale((s) => Math.max(0.6, Math.round((s - 0.2) * 10) / 10))}
            title="Zoom out"
          >
            <ZoomOut className="h-4 w-4" />
          </Button>
          <span className="text-xs w-12 text-center">{Math.round(scale * 100)}%</span>
          <Button
            size="icon"
            variant="ghost"
            onClick={() => setScale((s) => Math.min(3.0, Math.round((s + 0.2) * 10) / 10))}
            title="Zoom in"
          >
            <ZoomIn className="h-4 w-4" />
          </Button>
          <Button
            size="icon"
            variant={twoPageSpread ? "secondary" : "ghost"}
            onClick={() => setTwoPageSpread(!twoPageSpread)}
            title="Two pages"
          >
            <Columns2 className="h-4 w-4" />
          </Button>
          <Button
            size="icon"
            variant={pageBookmark ? "secondary" : "ghost"}
            onClick={() => void togglePageBookmark()}
            title={pageBookmark ? "Remove page bookmark" : "Bookmark this page"}
            data-testid="pdf-bookmark-btn"
            data-bookmarked={pageBookmark ? "true" : "false"}
          >
            <Bookmark className={`h-4 w-4 ${pageBookmark ? "fill-current" : ""}`} />
          </Button>
          <Button
            size="icon"
            variant={showAnnotations ? "secondary" : "ghost"}
            onClick={() => setShowAnnotations(!showAnnotations)}
            title="Notes & highlights"
            data-testid="pdf-annotations-btn"
          >
            <NotebookPen className="h-4 w-4" />
          </Button>
          <Button
            size="icon"
            variant={invertDark ? "secondary" : "ghost"}
            onClick={() => setInvertDark(!invertDark)}
            title="Invert colors"
          >
            <Moon className="h-4 w-4" />
          </Button>
          <Button size="icon" variant="ghost" onClick={onClose} data-testid="close-pdf-btn">
            <X className="h-5 w-5" />
          </Button>
        </div>
      </div>

      <div className="flex-1 flex min-h-0 overflow-hidden">
      <div
        className="flex-1 overflow-auto bg-zinc-900 p-6 flex items-start justify-center gap-4"
        onMouseUp={captureSelection}
        onKeyUp={captureSelection}
        onTouchEnd={captureSelection}
        onScroll={() => selection && setSelection(null)}
      >
        {error ? (
          <div className="rounded border border-red-800 bg-red-950/60 p-4 text-sm text-red-200">
            {error}
          </div>
        ) : !pdfDoc ? (
          <div className="text-sm text-muted-foreground pt-16">
            Loading…
          </div>
        ) : (
          <div
            className={`flex gap-4 ${invertDark ? "invert hue-rotate-180" : ""}`}
            data-testid="pdf-canvas-container"
          >
            <PdfPageView
              doc={pdfDoc}
              pageNumber={pageNumber}
              scale={scale}
              annotations={annotations.annotations}
              canvasTestId="pdf-canvas-left"
            />
            {twoPageSpread && pageNumber + 1 <= numPages && (
              <PdfPageView
                doc={pdfDoc}
                pageNumber={pageNumber + 1}
                scale={scale}
                annotations={annotations.annotations}
              />
            )}
          </div>
        )}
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
        <div className="flex items-center justify-between px-4 h-12 border-t border-zinc-800 bg-zinc-950 shrink-0 text-xs">
          <Button
            size="sm"
            variant="outline"
            disabled={pageNumber <= 1}
            onClick={() => setPageNumber((p) => Math.max(1, p - (twoPageSpread ? 2 : 1)))}
            data-testid="pdf-prev-btn"
          >
            <ChevronLeft className="h-4 w-4" /> Prev Page
          </Button>
          <span className="text-muted-foreground" data-testid="pdf-page-indicator">
            Page {pageNumber} of {numPages}
          </span>
          <Button
            size="sm"
            variant="outline"
            disabled={pageNumber >= numPages}
            onClick={() => setPageNumber((p) => Math.min(numPages, p + (twoPageSpread ? 2 : 1)))}
            data-testid="pdf-next-btn"
          >
            Next Page <ChevronRight className="h-4 w-4" />
          </Button>
        </div>
      )}
    </div>
  );
}

/**
 * One PDF page: canvas render, a pdf.js text layer (for real text selection) and highlight
 * rectangles stored in normalized 0..1 page coordinates, so they survive zoom changes.
 */
function PdfPageView({
  doc,
  pageNumber,
  scale,
  annotations,
  canvasTestId,
}: {
  doc: pdfjsLib.PDFDocumentProxy;
  pageNumber: number;
  scale: number;
  annotations: AnnotationDto[];
  canvasTestId?: string;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const textRef = useRef<HTMLDivElement | null>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);

  useEffect(() => {
    let cancelled = false;
    let textLayer: pdfjsLib.TextLayer | null = null;
    let renderTask: pdfjsLib.RenderTask | null = null;
    void (async () => {
      const page = await doc.getPage(pageNumber);
      const canvas = canvasRef.current;
      const textDiv = textRef.current;
      if (cancelled || !canvas || !textDiv) return;
      const viewport = page.getViewport({ scale });
      canvas.width = Math.floor(viewport.width);
      canvas.height = Math.floor(viewport.height);
      setSize({ w: canvas.width, h: canvas.height });
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      renderTask = page.render({ canvasContext: ctx, viewport, canvas });
      try {
        await renderTask.promise;
      } catch {
        return; // cancelled by a newer render
      }
      if (cancelled) return;
      textDiv.replaceChildren();
      textLayer = new pdfjsLib.TextLayer({ textContentSource: page.streamTextContent(), container: textDiv, viewport });
      await textLayer.render().catch(() => undefined);
    })();
    return () => {
      cancelled = true;
      renderTask?.cancel();
      textLayer?.cancel();
    };
  }, [doc, pageNumber, scale]);

  const highlights = annotations.filter(
    (a) => a.kind !== "bookmark" && a.locator.type === "pdf_page" && a.locator.page_number === pageNumber
  );

  return (
    <div
      className="relative rounded shadow-2xl bg-white"
      data-pdf-page={pageNumber}
      style={{
        width: size?.w,
        height: size?.h,
        ["--scale-factor" as string]: scale,
        ["--total-scale-factor" as string]: scale,
      }}
    >
      <canvas ref={canvasRef} className="block rounded" data-testid={canvasTestId} />
      <div className="pointer-events-none absolute inset-0 z-[1]" aria-hidden>
        {highlights.map((a) =>
          a.locator.type === "pdf_page" ? (
            <div key={a.id} data-testid={`pdf-highlight-${a.id}`} data-color={a.color ?? "yellow"} data-rects={a.locator.rects.length}>
              {a.locator.rects.map((r, i) => (
                <div
                  key={i}
                  className="absolute rounded-[2px]"
                  style={{
                    left: `${r.x * 100}%`,
                    top: `${r.y * 100}%`,
                    width: `${r.width * 100}%`,
                    height: `${r.height * 100}%`,
                    background: HIGHLIGHT_CSS[a.color ?? "yellow"] ?? HIGHLIGHT_CSS.yellow,
                    mixBlendMode: "multiply",
                  }}
                />
              ))}
            </div>
          ) : null
        )}
      </div>
      <div ref={textRef} className="textLayer z-[2]" data-testid={canvasTestId ? "pdf-text-layer" : undefined} />
    </div>
  );
}
