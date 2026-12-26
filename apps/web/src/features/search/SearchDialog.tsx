import { useEffect, useMemo, useRef, useState } from "react";
import { BookOpen, Disc3, Film, Headphones, Mic, Play, Search, Tv, type LucideIcon } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { ArtworkImage, Dialog, IconButton, Input, List, ListRow, Segmented, Skeleton } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { openTitle } from "../../lib/detailStore";
import { useSearch } from "../../lib/queries";
import { resumeAtMs } from "../../lib/resume";
import { artUrl } from "../detail/parts";
import { resumeProgress, toQueueItem } from "../listen/audio";

type SearchScope = "all" | "watch" | "listen" | "read";

const SCOPES: { value: SearchScope; label: string; testid: string }[] = [
  { value: "all", label: "All", testid: "search-tab-all" },
  { value: "watch", label: "Watch", testid: "search-tab-watch" },
  { value: "listen", label: "Listen", testid: "search-tab-listen" },
  { value: "read", label: "Read", testid: "search-tab-read" },
];

const KIND_ICON: Record<string, LucideIcon> = {
  movie: Film,
  series: Tv,
  season: Tv,
  episode: Tv,
  video_podcast: Tv,
  unclassified_video: Film,
  extra: Film,
  album: Disc3,
  track: Disc3,
  artist: Disc3,
  unclassified_audio: Disc3,
  audiobook: Headphones,
  podcast_show: Mic,
  podcast_episode: Mic,
  ebook: BookOpen,
  unclassified_ebook: BookOpen,
};

const GROUP_META: { tab: "watch" | "listen" | "read"; label: string }[] = [
  { tab: "watch", label: "Watch" },
  { tab: "listen", label: "Listen" },
  { tab: "read", label: "Read" },
];

function detailLine(item: MediaItemSummaryDto): string {
  const parts: string[] = [];
  if (item.item_kind === "episode" && item.season_number != null && item.episode_number != null) {
    parts.push(`S${String(item.season_number).padStart(2, "0")}E${String(item.episode_number).padStart(2, "0")}`);
  }
  if (item.author_or_artist) parts.push(item.author_or_artist);
  if (item.subtitle && item.subtitle !== item.author_or_artist) parts.push(item.subtitle);
  if (item.year) parts.push(String(item.year));
  if (item.ebook_format) parts.push(item.ebook_format.toUpperCase());
  const progress = resumeProgress(item);
  if (progress && progress.percent_complete > 0 && !progress.completed) {
    parts.push(`${Math.round(progress.percent_complete * 100)}%`);
  }
  return parts.join(" · ") || item.item_kind.replace(/_/g, " ");
}

function isAudioPlayable(item: MediaItemSummaryDto): boolean {
  return (
    item.item_kind === "track" ||
    item.item_kind === "audiobook" ||
    (item.item_kind === "podcast_episode" && item.client_tab === "listen") ||
    item.item_kind === "unclassified_audio"
  );
}

function isVideoPlayable(item: MediaItemSummaryDto): boolean {
  return (
    item.item_kind === "movie" ||
    item.item_kind === "episode" ||
    (item.item_kind === "podcast_episode" && item.client_tab === "watch") ||
    item.item_kind === "unclassified_video"
  );
}

/**
 * Global search across Watch, Listen and Read. Arrow keys move across grouped results, Enter opens
 * the selected item (detail page, audio queue or book reader) and Escape closes.
 */
export function SearchDialog({
  open,
  onClose,
  onPlayVideo,
  onOpenBook,
}: {
  open: boolean;
  onClose: () => void;
  onPlayVideo: (item: { id: string; title: string; startPositionMs?: number }) => void;
  onOpenBook: (book: MediaItemSummaryDto) => void;
}) {
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  const [scope, setScope] = useState<SearchScope>("all");
  const [activeIdx, setActiveIdx] = useState(0);
  const listRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const t = window.setTimeout(() => setDebounced(query.trim()), 120);
    return () => window.clearTimeout(t);
  }, [query, open]);

  // Reset selection when opening or switching query/scope.
  useEffect(() => {
    setActiveIdx(0);
  }, [debounced, scope, open]);

  const tabParam = scope === "all" ? null : scope;
  const searchQuery = useSearch(open ? debounced : "", tabParam);
  const results = searchQuery.data ?? [];

  const groups = useMemo(() => {
    const out: { tab: string; label: string; items: { item: MediaItemSummaryDto; flatIndex: number }[] }[] = [];
    let flatIndex = 0;
    // Results come best first: the section holding the best match leads, so Enter opens it.
    const best = (tab: string) => results.findIndex((r) => r.client_tab === tab);
    for (const meta of [...GROUP_META].sort((a, b) => best(a.tab) - best(b.tab))) {
      const matched = results.filter((r) => r.client_tab === meta.tab);
      if (matched.length === 0) continue;
      out.push({
        tab: meta.tab,
        label: meta.label,
        items: matched.map((item) => ({ item, flatIndex: flatIndex++ })),
      });
    }
    const knownTabs = new Set(GROUP_META.map((g) => g.tab));
    const other = results.filter((r) => !knownTabs.has(r.client_tab as "watch" | "listen" | "read"));
    if (other.length > 0) {
      out.push({
        tab: "other",
        label: "Other",
        items: other.map((item) => ({ item, flatIndex: flatIndex++ })),
      });
    }
    return out;
  }, [results]);

  const flatItems = useMemo(() => groups.flatMap((g) => g.items.map((x) => x.item)), [groups]);

  useEffect(() => {
    const active = listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    active?.scrollIntoView({ block: "nearest" });
  }, [activeIdx, flatItems.length]);

  const openItem = (item: MediaItemSummaryDto) => {
    onClose();
    if (item.item_kind === "ebook" || item.item_kind === "unclassified_ebook") {
      onOpenBook(item);
      return;
    }
    if ((item.item_kind === "track" || item.item_kind === "unclassified_audio") && !item.parent_id) {
      useAudioStore.getState().playQueue([toQueueItem(item)], 0);
      return;
    }
    openTitle(item);
  };

  const playNow = (item: MediaItemSummaryDto) => {
    onClose();
    if (isVideoPlayable(item)) {
      onPlayVideo({ id: item.id, title: item.title, startPositionMs: resumeAtMs(item) });
      return;
    }
    if (isAudioPlayable(item)) {
      useAudioStore.getState().playQueue([toQueueItem(item)], 0);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (flatItems.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIdx((i) => (i + 1) % flatItems.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIdx((i) => (i - 1 + flatItems.length) % flatItems.length);
    } else if (e.key === "Enter") {
      const picked = flatItems[activeIdx] ?? flatItems[0];
      if (picked) {
        e.preventDefault();
        openItem(picked);
      }
    }
  };

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Search"
      size="lg"
      data-testid="global-search-dialog"
      bodyClassName="space-y-4"
    >
      <div className="space-y-3">
        <div className="relative">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            data-autofocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Search movies, shows, music, books…"
            className="pl-9"
            aria-label="Search library"
            data-testid="global-search-input"
          />
        </div>
        <Segmented options={SCOPES} value={scope} onChange={setScope} />
      </div>

      <div ref={listRef} className="min-h-40 space-y-5" role="listbox" aria-label="Search results" data-testid="global-search-results">
        {!debounced ? (
          <p className="py-10 text-center text-sm text-muted-foreground" data-testid="global-search-hint">
            Type a title, artist, author, narrator or show. Use ↑ ↓ and Enter to open.
          </p>
        ) : searchQuery.isPending ? (
          <div className="space-y-2 py-2">
            <Skeleton className="h-14 w-full rounded-lg" />
            <Skeleton className="h-14 w-full rounded-lg" />
            <Skeleton className="h-14 w-full rounded-lg" />
          </div>
        ) : flatItems.length === 0 ? (
          <p className="py-10 text-center text-sm text-muted-foreground" data-testid="global-search-empty">
            No matches for &ldquo;{debounced}&rdquo;.
          </p>
        ) : (
          groups.map((group) => (
            <List key={group.tab} title={group.label} data-testid={`search-group-${group.tab}`}>
              {group.items.map(({ item, flatIndex }) => {
                const Icon = KIND_ICON[item.item_kind] ?? Film;
                const cover = artUrl(item.poster_artifact_id);
                const selected = flatIndex === activeIdx;
                return (
                  <ListRow
                    key={item.id}
                    leading={
                      cover ? (
                        <ArtworkImage
                          src={cover}
                          alt=""
                          className="h-10 w-10 rounded-md object-cover bg-muted"
                        />
                      ) : (
                        <span className="grid size-10 place-items-center rounded-md bg-tint-950 text-tint-300">
                          <Icon className="h-5 w-5" />
                        </span>
                      )
                    }
                    title={item.title}
                    detail={detailLine(item)}
                    active={selected}
                    role="option"
                    aria-selected={selected}
                    onClick={() => openItem(item)}
                    data-testid={`search-result-${item.id}`}
                    data-title={item.title}
                    trailing={
                      (isVideoPlayable(item) || isAudioPlayable(item)) && (
                        <IconButton
                          icon={Play}
                          label={`Play ${item.title}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            playNow(item);
                          }}
                          data-testid={`search-play-${item.id}`}
                        />
                      )
                    }
                  />
                );
              })}
            </List>
          ))
        )}
      </div>
    </Dialog>
  );
}
