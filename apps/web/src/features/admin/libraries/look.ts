import type { LibraryDto, LibraryStatsDto } from "@prism/api-client";
import { useArtworkAccent } from "@prism/ui";
import { artUrl } from "../../detail/parts";
import { CONTENT_TYPES } from "../shared";

type ItemKind = LibraryStatsDto["items"][number]["item_kind"];

/** Singular and plural names for the kinds a library's stats count. */
const KIND_NAMES: Partial<Record<ItemKind, [string, string]>> = {
  movie: ["movie", "movies"],
  series: ["show", "shows"],
  episode: ["episode", "episodes"],
  album: ["album", "albums"],
  track: ["song", "songs"],
  audiobook: ["audiobook", "audiobooks"],
  podcast_show: ["podcast", "podcasts"],
  podcast_episode: ["podcast episode", "podcast episodes"],
  ebook: ["book", "books"],
  extra: ["extra", "extras"],
  unclassified_video: ["unsorted video", "unsorted videos"],
  unclassified_audio: ["unsorted audio file", "unsorted audio files"],
  unclassified_ebook: ["unsorted book", "unsorted books"],
};

/** Things you play or read, not what groups them (shows, seasons, albums, artists). */
const MEDIA_KINDS = new Set<ItemKind>([
  "movie",
  "episode",
  "track",
  "audiobook",
  "podcast_episode",
  "ebook",
  "unclassified_video",
  "unclassified_audio",
  "unclassified_ebook",
]);

/** "songs" (or "song" for one). Null for kinds not worth a line (seasons, artists). */
export function kindName(kind: ItemKind, n: number): string | null {
  const names = KIND_NAMES[kind];
  return names ? (n === 1 ? names[0] : names[1]) : null;
}

/** "312 songs", or null like {@link kindName}. */
export function kindCount(kind: ItemKind, n: number): string | null {
  const name = kindName(kind, n);
  return name ? `${n.toLocaleString()} ${name}` : null;
}

/** How many things a library holds to play or read. */
export const mediaCount = (stats?: LibraryStatsDto) =>
  stats?.items.reduce((sum, k) => sum + (MEDIA_KINDS.has(k.item_kind) ? k.count : 0), 0) ?? 0;

export const typeLabel = (lib: LibraryDto) => CONTENT_TYPES.find((t) => t.value === lib.content_type)?.label ?? lib.content_type;

/** The app's own violet, for a library with no color and no picture. */
export const PRISM_VIOLET = "#8b5cf6";

/** A library's picture URL, and the color its card and page wear: chosen, else the picture's. */
export function useLibraryLook(lib: LibraryDto) {
  const image = artUrl(lib.image_artifact_id);
  const fromArt = useArtworkAccent(lib.color ? null : image);
  return { image, color: lib.color ?? fromArt?.color ?? PRISM_VIOLET };
}
