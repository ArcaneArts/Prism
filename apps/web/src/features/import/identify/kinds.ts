import { BookHeadphones, BookOpen, Disc3, Film, Mic, Music, Tv, type LucideIcon } from "lucide-react";
import type { IdentifyCandidateDto } from "@prism/api-client";

export type IdentifySearchKind = "movie" | "tv" | "track" | "album" | "audiobook" | "podcast" | "ebook";

export const KIND_TABS: { id: IdentifySearchKind; label: string; icon: LucideIcon }[] = [
  { id: "movie", label: "Movie", icon: Film },
  { id: "tv", label: "TV", icon: Tv },
  { id: "track", label: "Music", icon: Music },
  { id: "album", label: "Album", icon: Disc3 },
  { id: "audiobook", label: "Audiobook", icon: BookHeadphones },
  { id: "podcast", label: "Podcast", icon: Mic },
  { id: "ebook", label: "Ebook", icon: BookOpen },
];

export const QUERY_PLACEHOLDER: Record<IdentifySearchKind, string> = {
  movie: "Movie title",
  tv: "Series title",
  track: "Track title",
  album: "Album title",
  audiobook: "Audiobook title",
  podcast: "Podcast name",
  ebook: "Book title",
};

/** Kinds whose search can be narrowed by a person: the artist for music, the author for books. */
export const PERSON_LABEL: Partial<Record<IdentifySearchKind, string>> = {
  track: "Artist",
  album: "Artist",
  audiobook: "Author",
  ebook: "Author",
};

const AUDIO_EXTENSIONS = [".mp3", ".flac", ".m4a", ".opus", ".ogg", ".wav"];

export function inferIdentifyKind(filename: string): IdentifySearchKind {
  const lower = filename.toLowerCase();
  if ([".epub", ".pdf", ".cbz", ".cbr", ".cb7"].some((ext) => lower.endsWith(ext))) return "ebook";
  if (lower.endsWith(".m4b")) return "audiobook";
  if (AUDIO_EXTENSIONS.some((ext) => lower.endsWith(ext))) {
    return lower.includes("podcast") ? "podcast" : "track";
  }
  if (/s\d{1,2}e\d{1,2}/i.test(lower)) return "tv";
  return "movie";
}

/** The search kind for an item ingest already filed, falling back to the file name. */
export function kindForItem(itemKind: string | null | undefined, filename: string): IdentifySearchKind {
  switch (itemKind) {
    case "movie":
      return "movie";
    case "episode":
    case "series":
    case "season":
      return "tv";
    case "track":
      return "track";
    case "album":
      return "album";
    case "audiobook":
      return "audiobook";
    case "podcast_episode":
    case "podcast":
      return "podcast";
    case "ebook":
      return "ebook";
    default:
      return inferIdentifyKind(filename);
  }
}

export function itemKindFor(kind: IdentifySearchKind): IdentifyCandidateDto["item_kind"] {
  switch (kind) {
    case "tv":
      return "episode";
    case "track":
      return "track";
    case "album":
      return "album";
    case "audiobook":
      return "audiobook";
    case "podcast":
      return "podcast_episode";
    case "ebook":
      return "ebook";
    default:
      return "movie";
  }
}

/** A readable search from a file name: no extension, separators as spaces. */
export function queryFromFilename(filename: string): string {
  return filename
    .replace(/(\.[a-z0-9]{2,4})+$/i, "")
    .replace(/[._]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

export const PROVIDER_LABEL: Record<string, string> = {
  acoustid: "AcoustID",
  audible: "Audible",
  itunes_podcast: "iTunes",
  keyframe_hash: "Keyframes",
  musicbrainz: "MusicBrainz",
  openlibrary: "Open Library",
  tmdb: "TMDB",
};
