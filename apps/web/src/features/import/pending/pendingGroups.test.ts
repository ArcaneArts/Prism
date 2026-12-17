import { describe, expect, it } from "vitest";
import type { PendingObjectDto } from "@prism/api-client";
import { bulkSummary, groupPending, sourceObjectIds, suggestionPicks } from "./pendingGroups";

function row(id: string, extra: Partial<PendingObjectDto> = {}): PendingObjectDto {
  return {
    source_object_id: id,
    source_id: "src",
    filename: `${id}.mkv`,
    relative_path: `TV/${id}.mkv`,
    detected_kind: "video",
    processing_state: "ready",
    size_bytes: 1,
    discovered_at: "2026-01-01T00:00:00Z",
    ...extra,
  };
}

const suggestion = (id: string, confidence: number) => ({
  id,
  confidence,
  created_at: "2026-01-01T00:00:00Z",
  evidence: "",
  external_id: "1",
  item_kind: "episode" as const,
  provider: "tvmaze",
  title: "Comet Watch",
});

describe("groupPending", () => {
  it("groups by key, orders episodes and leaves lone files as rows", () => {
    const show = { group_key: "show:comet watch", group_label: "Comet Watch" };
    const layout = groupPending([
      row("e2", { ...show, season_number: 1, episode_number: 2 }),
      row("movie"),
      row("e1", { ...show, season_number: 1, episode_number: 1 }),
      row("song", { group_key: "album:x|", group_label: "X" }),
      row("s2e1", { ...show, season_number: 2, episode_number: 1 }),
    ]);
    expect(layout.groups).toHaveLength(1);
    expect(layout.groups[0]!.show).toBe(true);
    expect(layout.groups[0]!.label).toBe("Comet Watch");
    expect(layout.groups[0]!.rows.map((r) => r.source_object_id)).toEqual(["e1", "e2", "s2e1"]);
    expect(layout.single.map((r) => r.source_object_id)).toEqual(["movie", "song"]);
  });

  it("marks album and folder groups as not shows", () => {
    const album = { group_key: "album:night songs|ada", group_label: "Night Songs · Ada" };
    const layout = groupPending([row("a", album), row("b", album)]);
    expect(layout.groups[0]!.show).toBe(false);
    expect(layout.single).toEqual([]);
  });
});

describe("suggestionPicks", () => {
  it("takes each file's top suggestion once, above the bar", () => {
    const rows = [
      row("a", { top_suggestion: suggestion("sa", 0.95) }),
      row("a", { library_id: "other", top_suggestion: suggestion("sa", 0.95) }),
      row("b", { top_suggestion: suggestion("sb", 0.5) }),
      row("c"),
    ];
    expect(suggestionPicks(rows, 0.8)).toEqual([{ source_object_id: "a", suggestion_id: "sa" }]);
    expect(suggestionPicks(rows)).toHaveLength(2);
    expect(sourceObjectIds(rows)).toEqual(["a", "b", "c"]);
  });
});

describe("bulkSummary", () => {
  it("names the first failure", () => {
    const rows = [row("a"), row("b")];
    expect(bulkSummary({ identified: ["i1", "i2"], failed: [] }, rows)).toEqual({ message: "Identified 2 titles", failed: false });
    expect(bulkSummary({ identified: ["i1"], failed: [{ source_object_id: "b", error: "no episode number" }] }, rows)).toEqual({
      message: "Identified 1; 1 file couldn't be identified (b.mkv: no episode number)",
      failed: true,
    });
  });
});
