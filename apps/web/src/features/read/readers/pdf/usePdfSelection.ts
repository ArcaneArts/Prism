import { useCallback, useState } from "react";
import type { PdfRectDto } from "@prism/api-client";

export interface PdfSelection {
  page: number;
  /** Normalized 0..1 page rectangles, so highlights survive zoom. */
  rects: PdfRectDto[];
  text: string;
  x: number;
  y: number;
}

/** Turns a text-layer selection inside one page (`[data-pdf-page]`) into normalized rectangles. */
export function usePdfSelection() {
  const [selection, setSelection] = useState<PdfSelection | null>(null);

  const capture = useCallback(() => {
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
    const round = (v: number) => Math.round(v * 10_000) / 10_000;
    const rects = Array.from(range.getClientRects())
      .filter((r) => r.width > 1 && r.height > 1)
      .map((r) => {
        const x = clamp((r.left - box.left) / box.width);
        const y = clamp((r.top - box.top) / box.height);
        return {
          x: round(x),
          y: round(y),
          width: round(Math.min(1 - x, r.width / box.width)),
          height: round(Math.min(1 - y, r.height / box.height)),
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

  const clear = useCallback(() => {
    window.getSelection()?.removeAllRanges();
    setSelection(null);
  }, []);

  return { selection, capture, clear, dismiss: () => setSelection(null) };
}
