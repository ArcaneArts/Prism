import { useMutation } from "@tanstack/react-query";
import { Headphones, Layers } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { Card, errorText, toast } from "@prism/ui";
import { useSeriesProgress } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { playAll } from "../listen/audio";

/** How far through each series you are, with a link to the next unread book. */
export function SeriesProgressCard({ onOpenBook }: { onOpenBook: (book: MediaItemSummaryDto) => void }) {
  const series = useSeriesProgress().data;
  const lookup = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (id: string) => prismClient.getItemDetail(id),
  });
  function openNext(id: string) {
    const profile = prismClient.profileSignal;
    // Per-click callbacks only run for the latest selection while this card is mounted.
    lookup.mutate(id, {
      onSuccess: ({ summary }) => {
        if (profile.aborted) return;
        if (summary.item_kind === "audiobook") playAll([summary]);
        else if (summary.item_kind === "ebook") onOpenBook(summary);
        else toast("This volume is no longer available.", "error");
      },
      onError: (error) => {
        if (!profile.aborted) toast(errorText(error), "error");
      },
    });
  }
  return (
    <Card className="space-y-3 p-4" data-testid="series-progress">
      <h2 className="flex items-center gap-2 text-sm font-semibold">
        <Layers className="h-4 w-4 text-tint-300" /> Series
      </h2>
      {series?.length === 0 && <p className="text-xs text-muted-foreground">No series yet.</p>}
      {series?.map((s) => {
        const next = s.next_item_id;
        const audio = s.kind === "audiobook";
        const pending = lookup.isPending && lookup.variables === next;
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
              {audio && <Headphones className="size-3.5 shrink-0" aria-label="Audiobook" />}
              <span className="flex-1 truncate font-medium">{s.series_name}</span>
              <span className="text-muted-foreground">
                {s.completed_items} of {s.total_items} {audio ? "finished" : "read"}
              </span>
            </div>
            <div className="h-1.5 overflow-hidden rounded-full bg-border">
              <div className="h-full rounded-full bg-primary" style={{ width: `${pct}%` }} />
            </div>
            {next && s.next_item_title && (
              <button
                type="button"
                className="min-h-8 rounded text-left text-xs text-tint-300 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring aria-disabled:opacity-50"
                aria-disabled={pending}
                aria-busy={pending}
                onClick={() => !pending && openNext(next)}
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
