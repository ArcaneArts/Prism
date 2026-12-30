import type { ReactNode } from "react";
import type { MediaItemSummaryDto, WatchItemKind } from "@prism/api-client";
import { Skeleton } from "@prism/ui";
import { MorePages } from "../../components/MorePages";
import { useWatchItems } from "../../lib/queries";
import { CatalogError } from "./CatalogError";
import { Grid } from "./shelves";

/** Watch > Shows and > Podcasts: every one, newest first, loaded a page at a time as the grid scrolls. */
export function AllTitles({ kind, libraryId, newest, card, empty, testid }: {
  kind: WatchItemKind;
  libraryId?: string;
  /** The home's shelf: the first of them, shown until the list arrives. */
  newest: MediaItemSummaryDto[];
  card: (item: MediaItemSummaryDto) => ReactNode;
  empty: ReactNode;
  testid: string;
}) {
  const list = useWatchItems(kind, libraryId ?? null);
  const items = list.data ?? newest;
  if (items.length === 0) {
    if (list.data) return empty;
    if (!list.isError) return <Skeleton className="h-40 w-full" />;
    const title = kind === "series" ? "Couldn’t load shows" : "Couldn’t load podcasts";
    return <CatalogError title={title} error={list.error} retry={() => void list.refetch()} />;
  }
  return (
    <Grid testid={testid}>
      {items.map((item) => card(item))}
      <MorePages list={list} />
    </Grid>
  );
}
