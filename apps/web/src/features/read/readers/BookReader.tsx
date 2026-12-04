import type { MediaItemSummaryDto } from "@prism/api-client";
import { EpubReader } from "./epub/EpubReader";
import { PdfReader } from "./pdf/PdfReader";

/** Opens the right reader for the book's format (EPUB unless it says PDF). */
export function BookReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  return (book.ebook_format ?? "epub").toLowerCase() === "pdf" ? <PdfReader book={book} onClose={onClose} /> : <EpubReader book={book} onClose={onClose} />;
}
