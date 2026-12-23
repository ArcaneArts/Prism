import { useEffect, useRef, useState } from "react";
import type { AnnotationDto } from "@prism/api-client";
import { HIGHLIGHT_CSS } from "../../../../lib/useAnnotations";
import { pdfjsLib } from "./pdfjs";

/**
 * One PDF page: canvas render, a pdf.js text layer (for real text selection) and highlight
 * rectangles stored in normalized 0..1 page coordinates, so they survive zoom changes.
 */
export function PdfPageView({
  doc,
  pageNumber,
  scale,
  annotations,
  canvasTestId,
  onError,
}: {
  doc: pdfjsLib.PDFDocumentProxy;
  pageNumber: number;
  scale: number;
  annotations: AnnotationDto[];
  canvasTestId?: string;
  onError: () => void;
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
      if (!ctx) return onError();
      renderTask = page.render({ canvasContext: ctx, viewport, canvas });
      await renderTask.promise;
      if (cancelled) return;
      textDiv.replaceChildren();
      textLayer = new pdfjsLib.TextLayer({ textContentSource: page.streamTextContent(), container: textDiv, viewport });
      await textLayer.render().catch(() => undefined);
    })().catch(() => {
      if (!cancelled) onError();
    });
    return () => {
      cancelled = true;
      renderTask?.cancel();
      textLayer?.cancel();
    };
  }, [doc, pageNumber, scale, onError]);

  const highlights = annotations.filter((a) => a.kind !== "bookmark" && a.locator.type === "pdf_page" && a.locator.page_number === pageNumber);

  return (
    <div
      className="relative shrink-0 rounded bg-white shadow-2xl"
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
          ) : null,
        )}
      </div>
      <div ref={textRef} className="textLayer z-[2]" data-testid={canvasTestId ? "pdf-text-layer" : undefined} />
    </div>
  );
}
