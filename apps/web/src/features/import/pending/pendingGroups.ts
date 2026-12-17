import type { BulkResultDto, PendingObjectDto, SuggestionPickDto } from "@prism/api-client";

/** A suggestion this sure is accepted by "Accept confident" without opening each file. */
export const CONFIDENT = 0.8;

export interface PendingGroup {
  key: string;
  label: string;
  /** Episodes of one show: the group can be identified as a whole show at once. */
  show: boolean;
  rows: PendingObjectDto[];
}

export interface PendingLayout {
  groups: PendingGroup[];
  /** Files that share a group with no other file, or have none. */
  single: PendingObjectDto[];
}

/**
 * Rows grouped the way the worker keyed them (episodes by show, songs by album or folder). A group
 * of one is just a row. Groups keep the order of their first row; their rows run by season and
 * episode, then by name.
 */
export function groupPending(rows: PendingObjectDto[]): PendingLayout {
  const byKey = new Map<string, PendingObjectDto[]>();
  for (const row of rows) {
    if (!row.group_key) continue;
    const list = byKey.get(row.group_key);
    if (list) list.push(row);
    else byKey.set(row.group_key, [row]);
  }
  const groups: PendingGroup[] = [];
  const single: PendingObjectDto[] = [];
  const seen = new Set<string>();
  for (const row of rows) {
    const list = row.group_key ? byKey.get(row.group_key) : undefined;
    if (!list || list.length < 2) {
      single.push(row);
      continue;
    }
    if (seen.has(row.group_key!)) continue;
    seen.add(row.group_key!);
    groups.push({
      key: row.group_key!,
      label: row.group_label ?? row.group_key!,
      show: row.group_key!.startsWith("show:"),
      rows: [...list].sort(byEpisode),
    });
  }
  return { groups, single };
}

function byEpisode(a: PendingObjectDto, b: PendingObjectDto): number {
  return (
    (a.season_number ?? 0) - (b.season_number ?? 0) ||
    (a.episode_number ?? 0) - (b.episode_number ?? 0) ||
    a.filename.localeCompare(b.filename)
  );
}

/** Each file's top suggestion, once per file, when it is at least `min` sure. */
export function suggestionPicks(rows: PendingObjectDto[], min = 0): SuggestionPickDto[] {
  const picks = new Map<string, SuggestionPickDto>();
  for (const row of rows) {
    const top = row.top_suggestion;
    if (top && top.confidence >= min && !picks.has(row.source_object_id)) {
      picks.set(row.source_object_id, { source_object_id: row.source_object_id, suggestion_id: top.id });
    }
  }
  return [...picks.values()];
}

/** The files in rows, once each (a file can wait in two libraries). */
export function sourceObjectIds(rows: PendingObjectDto[]): string[] {
  return [...new Set(rows.map((r) => r.source_object_id))];
}

/** What a bulk action did, in words: the toast after it. */
export function bulkSummary(result: BulkResultDto, rows: PendingObjectDto[]): { message: string; failed: boolean } {
  const done = result.identified.length;
  const failed = result.failed.length;
  if (failed === 0) return { message: `Identified ${done} ${done === 1 ? "title" : "titles"}`, failed: false };
  const first = result.failed[0]!;
  const name = rows.find((r) => r.source_object_id === first.source_object_id)?.filename ?? "a file";
  const lead = done > 0 ? `Identified ${done}; ` : "";
  return {
    message: `${lead}${failed} ${failed === 1 ? "file" : "files"} couldn't be identified (${name}: ${first.error})`,
    failed: true,
  };
}
