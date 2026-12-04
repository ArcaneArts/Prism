import { useQueryClient } from "@tanstack/react-query";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { queryKeys } from "../../lib/queries";
import { prismClient } from "../../lib/store";

export function coverUrl(item: { poster_artifact_id?: string | null }): string | null {
  return item.poster_artifact_id ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.poster_artifact_id}`) : null;
}

/** "EPUB" or "PDF". */
export function bookFormat(book: MediaItemSummaryDto): string {
  return (book.ebook_format ?? "epub").toUpperCase();
}

/** Refetch the shelf list (counts) and every open shelf after a shelf changes. */
export function useRefreshShelves() {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: queryKeys.bookshelves() });
    void qc.invalidateQueries({ queryKey: queryKeys.bookshelfAll() });
  };
}
