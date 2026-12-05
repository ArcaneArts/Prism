import { BookHeadphones, Disc3, Mic, Mic2, Music, Tags, type LucideIcon } from "lucide-react";
import { cn } from "@prism/ui";

export type BrowseCategory = "artists" | "genres" | "albums" | "songs" | "podcasts" | "audiobooks";

export const BROWSE_CATEGORIES: { id: BrowseCategory; label: string; icon: LucideIcon }[] = [
  { id: "artists", label: "Artists", icon: Mic2 },
  { id: "genres", label: "Genres", icon: Tags },
  { id: "albums", label: "Albums", icon: Disc3 },
  { id: "songs", label: "Songs", icon: Music },
  { id: "podcasts", label: "Podcasts", icon: Mic },
  { id: "audiobooks", label: "Audiobooks", icon: BookHeadphones },
];

/**
 * Category tiles at the top of Browse. They work like tabs inside the page: the picked one is
 * tinted and the content below lists that category in full; picking it again goes back to the
 * overview.
 */
export function BrowseTiles({ value, onChange }: { value: BrowseCategory | null; onChange: (next: BrowseCategory | null) => void }) {
  return (
    <div role="tablist" aria-label="Browse" className="prism-stagger grid grid-cols-3 gap-2 sm:grid-cols-6" data-testid="browse-tiles">
      {BROWSE_CATEGORIES.map(({ id, label, icon: Icon }) => {
        const selected = value === id;
        return (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={selected}
            onClick={() => onChange(selected ? null : id)}
            data-testid={`browse-tile-${id}`}
            className={cn(
              "flex flex-col items-center justify-center gap-1.5 rounded-xl px-2 py-3.5 text-sm font-medium transition-colors duration-200",
              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
              selected
                ? "bg-tint-500/15 text-tint-300 ring-1 ring-inset ring-tint-500/35"
                : "bg-muted/40 text-muted-foreground hover:bg-muted hover:text-foreground active:bg-muted/80",
            )}
          >
            <Icon className="size-6" />
            {label}
          </button>
        );
      })}
    </div>
  );
}
