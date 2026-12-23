import type { SubtitleTrackDto } from "@prism/api-client";
import type { PlayerTrack } from "@prism/player";
import { describe, expect, it, vi } from "vitest";
import { embeddedSubtitle, preferredSidecar } from "./videoSubtitles";

vi.mock("./store", () => ({ prismClient: {} }));

describe("series subtitle preferences", () => {
  const full: SubtitleTrackDto = {
    id: "full", language: "fr", label: "French", format: "srt", url: "", is_default: false, is_forced: false,
  };
  const forced = { ...full, id: "forced", is_default: true, is_forced: true };
  const styled = { ...full, id: "styled", format: "ass", is_default: true };

  it("prefers full captions, then the default among formats the player can render", () => {
    const tracks = [forced, full, styled];
    expect(preferredSidecar(tracks, "fr", false)).toBe("full");
    expect(preferredSidecar(tracks, "fr", true)).toBe("styled");
    expect(preferredSidecar([forced], "fr", false)).toBe("forced");
  });

  it("leaves the episode default alone unless Off is explicit", () => {
    expect(preferredSidecar([full], "de", false)).toBeUndefined();
    expect(preferredSidecar([styled], "fr", false)).toBeUndefined();
    expect(preferredSidecar([full], "off", false)).toBeNull();
  });

  it("matches embedded tracks by language, including three-letter and regional tags", () => {
    const sub: PlayerTrack = { id: 3, trackType: "sub", lang: "fre", selected: false, codec: "srt", title: null };
    const selected = { ...sub, id: 4, lang: "fra_CA", selected: true };
    expect(embeddedSubtitle([sub], "fr")).toBe(sub);
    expect(embeddedSubtitle([sub, selected], "fr")).toBe(selected);
    expect(embeddedSubtitle([{ ...selected, sidecarId: full.id }, { ...sub, trackType: "audio" }], "fr")).toBeUndefined();
    expect(embeddedSubtitle([{ ...sub, lang: "cy" }], "cym")?.id).toBe(3);
  });
});
