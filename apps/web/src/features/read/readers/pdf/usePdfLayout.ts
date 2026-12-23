import { useEffect, useLayoutEffect, useState, type RefObject } from "react";
import type { pdfjsLib } from "./pdfjs";

export type PdfZoom = number | "width" | "page";
export const PAGE_GAP = 16;

type Size = { width: number; height: number };

export function fitScale(mode: PdfZoom, pane: Size, pages: Size[]) {
  if (typeof mode === "number") return mode;
  const width = pages.reduce((sum, p) => sum + p.width, 0);
  const height = Math.max(...pages.map(p => p.height));
  const available = pane.width - (pages.length - 1) * PAGE_GAP;
  if (available <= 0 || pane.height <= 0 || !width || !height) return null;
  const across = available / width;
  return mode === "width" ? across : Math.min(across, pane.height / height);
}

interface Sheet {
  doc: pdfjsLib.PDFDocumentProxy;
  first: number;
  count: number;
  pages: pdfjsLib.PDFPageProxy[];
}

export function usePdfLayout(
  pane: RefObject<HTMLDivElement | null>,
  doc: pdfjsLib.PDFDocumentProxy | null,
  first: number,
  count: number,
  onError: () => void,
) {
  const [zoom, setZoom] = useState<PdfZoom>(() => window.matchMedia("(width < 40rem)").matches ? "width" : 1.25);
  const [area, setArea] = useState<Size>({ width: 0, height: 0 });
  const [sheet, setSheet] = useState<Sheet | null>(null);

  useLayoutEffect(() => {
    if (!pane.current) return;
    const resize = new ResizeObserver(([entry]) => {
      if (entry) setArea(entry.contentRect);
    });
    resize.observe(pane.current);
    return () => resize.disconnect();
  }, [pane]);

  useEffect(() => {
    if (!doc) {
      setSheet(null);
      return;
    }
    let current = true;
    const requests = Array.from({ length: count }, (_, i) => doc.getPage(first + i));
    void Promise.all(requests).then(pages => {
      if (current) setSheet({ doc, first, count, pages });
    }).catch(() => {
      if (current) onError();
    });
    return () => { current = false; };
  }, [doc, first, count, onError]);

  const visible = sheet && sheet.doc === doc && sheet.first === first && sheet.count === count ? sheet.pages : [];
  const scale = fitScale(zoom, area, visible.map(page => page.getViewport({ scale: 1 })));
  return { zoom, setZoom, scale, visible };
}
