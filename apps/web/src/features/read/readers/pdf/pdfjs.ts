import * as pdfjsLib from "pdfjs-dist/legacy/build/pdf.mjs";
import { STORAGE_IDLE_MS, type RangeSource } from "@prism/player";

pdfjsLib.GlobalWorkerOptions.workerSrc = new URL("pdfjs-dist/legacy/build/pdf.worker.min.mjs", import.meta.url).toString();

export { pdfjsLib };

/**
 * Feeds pdf.js the byte ranges it asks for from a range source: an encrypted S3 object decrypted
 * in the browser, or a plain one read with a renewing link. PDF structure and visible pages
 * are requested directly from storage.
 */
class PrismPdfRangeTransport extends pdfjsLib.PDFDataRangeTransport {
  constructor(
    private readonly source: RangeSource,
    private readonly signal: AbortSignal,
    private readonly onFailure: () => void,
  ) {
    super(source.length, null);
  }

  override requestDataRange(begin: number, end: number): void {
    if (this.signal.aborted) return;
    // pdf.js has no rejection callback for a custom range. End the loading task on
    // failure instead of leaving it waiting for bytes that can never arrive.
    // Bound the complete operation too, including any signed-link renewal.
    const timer = window.setTimeout(this.onFailure, STORAGE_IDLE_MS * 3);
    void this.source.readRange(begin, end, this.signal).then((chunk) => {
      if (this.signal.aborted) return;
      if (chunk.length !== end - begin) return this.onFailure();
      this.onDataRange(begin, chunk);
    }).catch(() => {
      if (!this.signal.aborted) this.onFailure();
    }).finally(() => window.clearTimeout(timer));
  }
}

export type PdfLoad = Pick<pdfjsLib.PDFDocumentLoadingTask, "promise" | "destroy">;

export function openRangedPdf(source: RangeSource, signal: AbortSignal, onFailure: () => void): PdfLoad {
  const range = new PrismPdfRangeTransport(source, signal, onFailure);
  const rangeChunkSize = Math.min(65536, Math.max(256, Math.floor(source.length / 2)));
  // Terminating a pdf.js loading task while its parser awaits a custom range
  // rejects inside the worker. Own the parser so we can stop it directly until
  // the document opens. Rendering stays on the page's canvas.
  const worker = new pdfjsLib.PDFWorker();
  const task = pdfjsLib.getDocument({
    worker, range, rangeChunkSize, disableAutoFetch: true, disableStream: true, disableWorkerRendering: true,
  });
  let settled = false;
  return {
    promise: task.promise.finally(() => { settled = true; }),
    async destroy() {
      try {
        if (settled) await task.destroy();
      } finally {
        worker.destroy();
      }
    },
  };
}
