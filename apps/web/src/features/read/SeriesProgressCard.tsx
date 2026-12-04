import { Layers } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { Card } from "@prism/ui";
import { useSeriesProgress } from "../../lib/queries";

/** How far through each series you are, with a link to the next unread book. */
export function SeriesProgressCard({ books, onOpenBook }: { books: MediaItemSummaryDto[]; onOpenBook: (book: MediaItemSummaryDto) => void }) {
  const series = useSeriesProgress().data;
  return (
    <Card className="space-y-3 p-4" data-testid="series-progress">
      <h2 className="flex items-center gap-2 text-sm font-semibold">
        <Layers className="h-4 w-4 text-tint-300" /> Series
      </h2>
      {series?.length === 0 && <p className="text-xs text-muted-foreground">No series yet.</p>}
      {series?.map((s) => {
        const next = books.find((b) => b.id === s.next_item_id);
        const pct = Math.round((s.completed_items / Math.max(1, s.total_items)) * 100);
        return (
          <div
            key={`${s.series_name}-${s.kind}`}
            className="space-y-1"
            data-testid={`series-${s.series_name}`}
            data-completed={s.completed_items}
            data-total={s.total_items}
          >
            <div className="flex items-center gap-2 text-xs">
              <span className="flex-1 truncate font-medium">{s.series_name}</span>
              <span className="text-muted-foreground">
                {s.completed_items} of {s.total_items} read
              </span>
            </div>
            <div className="h-1.5 overflow-hidden rounded-full bg-border">
              <div className="h-full rounded-full bg-primary" style={{ width: `${pct}%` }} />
            </div>
            {s.next_item_title && (
              <button
                type="button"
                className="rounded text-xs text-tint-300 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                disabled={!next}
                onClick={() => next && onOpenBook(next)}
                data-testid={`series-next-${s.series_name}`}
              >
                Next: {s.next_series_index != null ? `#${s.next_series_index} ` : ""}
                {s.next_item_title}
              </button>
            )}
          </div>
        );
      })}
    </Card>
  );
}
