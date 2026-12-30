import { useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { BookHeadphones, Compass, Disc3, Mic, Mic2, Music, Tags, type LucideIcon } from "lucide-react";
import { Button, cn } from "@prism/ui";

export type BrowseCategory = "artists" | "genres" | "albums" | "songs" | "podcasts" | "audiobooks";

export const BROWSE_CATEGORIES: { id: BrowseCategory; label: string; icon: LucideIcon }[] = [
  { id: "artists", label: "Artists", icon: Mic2 },
  { id: "genres", label: "Genres", icon: Tags },
  { id: "albums", label: "Albums", icon: Disc3 },
  { id: "songs", label: "Songs", icon: Music },
  { id: "podcasts", label: "Podcasts", icon: Mic },
  { id: "audiobooks", label: "Audiobooks", icon: BookHeadphones },
];

const tabs = [{ id: null, label: "Overview", icon: Compass }, ...BROWSE_CATEGORIES];

export function BrowseTiles({ value, onChange }: { value: BrowseCategory | null; onChange: (next: BrowseCategory | null) => void }) {
  const selectedTab = useRef<HTMLButtonElement>(null);

  useLayoutEffect(() => {
    const tab = selectedTab.current;
    const strip = tab?.parentElement;
    if (!tab || !strip) return;
    if (strip.contains(document.activeElement)) tab.focus({ preventScroll: true });

    // Only scroll this row. The page may be partway down when returning from details.
    const reveal = () => {
      const left = tab.offsetLeft - strip.scrollLeft;
      const gutter = 12; // Keep the whole pill clear of the phone's edges.
      if (left < gutter || left + tab.offsetWidth > strip.clientWidth - gutter) {
        strip.scrollLeft = tab.offsetLeft - (strip.clientWidth - tab.offsetWidth) / 2;
      }
    };
    reveal();
    const observer = new ResizeObserver(reveal);
    observer.observe(strip);
    return () => observer.disconnect();
  }, [value]);

  function navigate(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    let next: number;
    switch (event.key) {
      case "Home": next = 0; break;
      case "End": next = tabs.length - 1; break;
      case "ArrowLeft": next = (index + tabs.length - 1) % tabs.length; break;
      case "ArrowRight": next = (index + 1) % tabs.length; break;
      default: return;
    }
    event.preventDefault();
    onChange(tabs[next]!.id);
  }

  return (
    <div
      role="tablist"
      aria-label="Browse"
      className="relative -mx-3 flex gap-1 overflow-x-auto overscroll-x-contain px-3 md:mx-0 md:px-0"
      data-testid="browse-tiles"
    >
      {tabs.map(({ id, label, icon: Icon }, index) => {
        const selected = value === id;
        const name = id ?? "overview";
        return (
          <Button
            key={name}
            ref={selected ? selectedTab : undefined}
            type="button"
            variant="ghost"
            role="tab"
            id={`browse-tab-${name}`}
            aria-controls="browse-panel"
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            onKeyDown={(event) => navigate(event, index)}
            onClick={() => onChange(selected ? null : id)}
            data-testid={`browse-tile-${name}`}
            className={cn(
              "h-11 shrink-0 gap-1.5 rounded-full px-4 md:h-9 md:px-3",
              "focus-visible:ring-inset focus-visible:ring-foreground motion-reduce:transition-none",
              selected ? "bg-tint-950 text-tint-200 hover:bg-tint-950 hover:text-tint-200" : "text-muted-foreground",
            )}
          >
            <Icon aria-hidden className="hidden size-4 lg:block" />
            {label}
          </Button>
        );
      })}
    </div>
  );
}
