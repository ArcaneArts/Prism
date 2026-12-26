import { useEffect, useRef } from "react";
import { Button } from "@prism/ui";
import type { PagedList } from "../lib/queries";

/** For a list that can hold thousands of rows: those off screen skip layout and paint. (It would clip a card's shadow.) */
export const LONG_LIST = "[&>*]:[contain-intrinsic-size:auto_3.5rem] [&>*]:[content-visibility:auto]";

/**
 * The end of a list that loads in pages: fetches the next page well before it comes into view.
 * Goes in the grid or list as its last child, so it only appears once the rows before it have.
 */
export function MorePages({ list }: { list: PagedList }) {
  const end = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list;
  useEffect(() => {
    const el = end.current;
    if (!el || isFetchingNextPage || isFetchNextPageError) return;
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void fetchNextPage();
    }, { rootMargin: "1500px 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);
  if (!hasNextPage) return null;
  return (
    <div ref={end} className="col-span-full flex w-full items-center justify-center py-4 text-sm text-muted-foreground" data-testid="more-pages">
      {isFetchNextPageError ? (
        <Button size="sm" variant="secondary" onClick={() => void fetchNextPage()} data-testid="more-pages-retry">
          Try again
        </Button>
      ) : (
        "Loading more…"
      )}
    </div>
  );
}
