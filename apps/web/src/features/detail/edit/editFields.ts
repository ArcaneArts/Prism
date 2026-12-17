import type { MediaItemDetailDto, UpdateItemMetadataRequest } from "@prism/api-client";

export type FieldKey =
  | "title"
  | "year"
  | "overview"
  | "original_title"
  | "author"
  | "narrator"
  | "series_name"
  | "series_index"
  | "artist"
  | "track_number"
  | "disc_number"
  | "show_name"
  | "season_number"
  | "episode_number";

export interface FieldSpec {
  key: FieldKey;
  label: string;
  /** `long` is a multi-line box; `integer` and `decimal` are numbers. */
  type: "text" | "long" | "integer" | "decimal";
  /** Shares a row with the next field on wide screens. */
  half?: boolean;
}

const F: Record<FieldKey, FieldSpec> = {
  title: { key: "title", label: "Title", type: "text" },
  year: { key: "year", label: "Year", type: "integer", half: true },
  overview: { key: "overview", label: "Summary", type: "long" },
  original_title: { key: "original_title", label: "Original title", type: "text", half: true },
  author: { key: "author", label: "Author", type: "text", half: true },
  narrator: { key: "narrator", label: "Narrator", type: "text", half: true },
  series_name: { key: "series_name", label: "Series", type: "text", half: true },
  series_index: { key: "series_index", label: "Book number", type: "decimal", half: true },
  artist: { key: "artist", label: "Artist", type: "text", half: true },
  track_number: { key: "track_number", label: "Track", type: "integer", half: true },
  disc_number: { key: "disc_number", label: "Disc", type: "integer", half: true },
  show_name: { key: "show_name", label: "Show", type: "text" },
  season_number: { key: "season_number", label: "Season", type: "integer", half: true },
  episode_number: { key: "episode_number", label: "Episode", type: "integer", half: true },
};

/** The fields the editor shows for a kind, in order. */
export function fieldsFor(kind: string): FieldSpec[] {
  const keys: FieldKey[] = (() => {
    switch (kind) {
      case "movie":
      case "series":
        return ["title", "original_title", "year", "overview"];
      case "audiobook":
        return ["title", "author", "narrator", "series_name", "series_index", "year", "overview"];
      case "ebook":
        return ["title", "author", "series_name", "series_index", "year", "overview"];
      case "album":
        return ["title", "artist", "year"];
      case "track":
        return ["title", "artist", "track_number", "disc_number"];
      case "podcast_episode":
        return ["title", "show_name", "season_number", "episode_number", "overview"];
      default:
        return ["title", "year", "overview"];
    }
  })();
  return keys.map((k) => F[k]);
}

/** Whether the kind has a wide backdrop besides its cover. */
export const hasBackdrop = (kind: string) => kind === "movie" || kind === "series";

const str = (v: string | number | null | undefined) => (v === null || v === undefined ? "" : String(v));

/** The form's starting values, from the item's detail. */
export function initialValues(detail: MediaItemDetailDto): Record<FieldKey, string> {
  const s = detail.summary;
  const book = detail.audiobook_meta ?? detail.ebook_meta;
  return {
    title: s.title,
    year: str(s.year),
    overview: str(s.overview),
    original_title: str(detail.original_title),
    author: str(book?.author),
    narrator: str(detail.audiobook_meta?.narrator),
    series_name: str(book?.series_name),
    series_index: str(book?.series_index),
    artist: s.item_kind === "album" ? str(s.author_or_artist) : str(detail.track_meta?.artist_name),
    track_number: str(detail.track_meta?.track_number),
    disc_number: str(detail.track_meta?.disc_number),
    show_name: str(detail.podcast_meta?.show_name),
    season_number: str(detail.podcast_meta?.season_number),
    episode_number: str(detail.podcast_meta?.episode_number),
  };
}

export class EditError extends Error {}

/**
 * The PATCH for what changed: untouched fields are left out, an emptied one is `null` (cleared),
 * numbers are parsed. Throws an `EditError` naming a field that can't be saved.
 */
export function buildRequest(
  kind: string,
  initial: Record<FieldKey, string>,
  values: Record<FieldKey, string>,
): UpdateItemMetadataRequest {
  const req: Record<string, unknown> = {};
  for (const f of fieldsFor(kind)) {
    const now = values[f.key].trim();
    if (now === initial[f.key].trim()) continue;
    if (f.key === "title") {
      if (!now) throw new EditError("The title can't be empty.");
      req.title = now;
      continue;
    }
    if (!now) {
      req[f.key] = null;
      continue;
    }
    if (f.type === "integer") {
      const n = Number(now);
      if (!Number.isInteger(n)) throw new EditError(`${f.label} must be a whole number.`);
      req[f.key] = n;
    } else if (f.type === "decimal") {
      const n = Number(now);
      if (!Number.isFinite(n)) throw new EditError(`${f.label} must be a number.`);
      req[f.key] = n;
    } else {
      req[f.key] = now;
    }
  }
  return req as UpdateItemMetadataRequest;
}
