import type { MediaItemSummaryDto } from "@prism/api-client";
import { ComicReader } from "./comic/ComicReader";
import { EpubReader } from "./epub/EpubReader";
import { PdfReader } from "./pdf/PdfReader";

const COMIC_FORMATS = new Set(["cbz", "cbr", "cb7"]);

/** Opens the right reader for the book's format (EPUB unless it says PDF or a comic archive). */
export function BookReader({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  const format = (book.ebook_format ?? "epub").toLowerCase();
  if (COMIC_FORMATS.has(format)) return <ComicReader book={book} onClose={onClose} />;
  return format === "pdf" ? <PdfReader key={book.id} book={book} onClose={onClose} /> : <EpubReader key={book.id} book={book} onClose={onClose} />;
}
