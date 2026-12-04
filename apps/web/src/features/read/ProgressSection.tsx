import { useState } from "react";
import { Download, Target } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { ActionButton, PageActions } from "@prism/ui";
import { runAction, useReadHome } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { downloadText } from "../../lib/useAnnotations";
import { AddGoalDialog, ReadingGoalsCard } from "./ReadingGoals";
import { SeriesProgressCard } from "./SeriesProgressCard";

/** Reading goals and series progress. Adding a goal and exporting notes are header actions. */
export function ProgressSection({ onOpenBook }: { onOpenBook: (book: MediaItemSummaryDto) => void }) {
  const home = useReadHome(null).data;
  const [adding, setAdding] = useState(false);
  return (
    <div className="grid gap-4 md:grid-cols-2">
      <PageActions>
        <ActionButton
          icon={Download}
          label="Export notes"
          variant="outline"
          onClick={() =>
            void runAction(async () => downloadText("prism-annotations.md", await prismClient.exportAllAnnotations()))
          }
          data-testid="export-all-annotations-btn"
        />
        <ActionButton icon={Target} label="Add goal" onClick={() => setAdding(true)} data-testid="goal-add-btn" />
      </PageActions>
      <ReadingGoalsCard />
      <SeriesProgressCard books={home?.all_books ?? []} onOpenBook={onOpenBook} />
      {adding && <AddGoalDialog onClose={() => setAdding(false)} />}
    </div>
  );
}
