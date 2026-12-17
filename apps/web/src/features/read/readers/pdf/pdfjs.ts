import * as pdfjsLib from "pdfjs-dist/legacy/build/pdf.mjs";
import type { RangeSource } from "@prism/player";

pdfjsLib.GlobalWorkerOptions.workerSrc = new URL("pdfjs-dist/legacy/build/pdf.worker.min.mjs", import.meta.url).toString();

export { pdfjsLib };

/**
 * Feeds pdf.js the byte ranges it asks for from a range source: an encrypted S3 object decrypted
 * in the browser, or a plain one read with a renewing link. Only the pages being viewed are
 * fetched (progressive, 0 worker media bytes).
 */
export class PrismPdfRangeTransport extends pdfjsLib.PDFDataRangeTransport {
  constructor(private readonly source: RangeSource) {
    super(source.length, null);
  }

  override requestDataRange(begin: number, end: number): void {
    void this.source
      .readRange(begin, end)
      .then((chunk) => {
        this.onDataRange(begin, chunk);
      })
      .catch((err) => {
        console.error("S3 PDF range transport error:", err);
      });
  }
}
