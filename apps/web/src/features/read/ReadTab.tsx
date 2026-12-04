import type { MediaItemSummaryDto } from "@prism/api-client";
import { LibrarySection } from "./LibrarySection";
import { ProgressSection } from "./ProgressSection";

interface ReadTabProps {
  section: string;
  onOpenBook: (book: MediaItemSummaryDto) => void;
  /** Absent on sub-profiles, which have no Import mode. */
  onGoPending?: () => void;
}

export function ReadTab({ section, onOpenBook, onGoPending }: ReadTabProps) {
  return (
    <div className="space-y-6" data-testid="read-tab">
      {section === "progress" ? (
        <ProgressSection onOpenBook={onOpenBook} />
      ) : (
        <LibrarySection onOpenBook={onOpenBook} onGoPending={onGoPending} />
      )}
    </div>
  );
}
