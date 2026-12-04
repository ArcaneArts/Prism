import * as pdfjsLib from "pdfjs-dist/legacy/build/pdf.mjs";
import type { EncryptedS3RangeReader } from "@prism/player";

pdfjsLib.GlobalWorkerOptions.workerSrc = new URL("pdfjs-dist/legacy/build/pdf.worker.min.mjs", import.meta.url).toString();

export { pdfjsLib };

/**
 * Feeds pdf.js byte ranges decrypted in the browser from an encrypted S3 object, so only the
 * pages being viewed are fetched (progressive, 0 worker media bytes).
 */
export class PrismPdfEncryptedRangeTransport extends pdfjsLib.PDFDataRangeTransport {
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
