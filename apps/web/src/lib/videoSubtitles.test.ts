import type { SubtitleTrackDto } from "@prism/api-client";
import type { PlayerTrack } from "@prism/player";
import { afterEach, describe, expect, it, vi } from "vitest";
import { attachVideoSubtitles, embeddedSubtitle, preferredSidecar, selectedSidecar } from "./videoSubtitles";

const getEmbeddedSubtitleVtt = vi.hoisted(() => vi.fn(() => new Promise<Blob>(() => {})));
vi.mock("./store", () => ({ prismClient: { getEmbeddedSubtitleVtt } }));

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

  it("uses a track inside the video when no subtitle file has the language", () => {
    const inside = { ...full, id: "inside", format: "vtt", stream_index: 3, is_default: true };
    expect(preferredSidecar([full, inside], "fr", false)).toBe("full");
    expect(preferredSidecar([{ ...full, language: "de" }, inside], "fr", false)).toBe("inside");
    expect(preferredSidecar([{ ...full, id: "forced", is_forced: true }, inside], "fr", false)).toBe("inside");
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

describe("tracks inside the video", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    getEmbeddedSubtitleVtt.mockClear();
  });

  function player(...tracks: [kind: string, language: string, mode: TextTrackMode][]) {
    const list = Object.assign(new EventTarget(), {
      tracks: tracks.map(([kind, language, mode], index) => track(String(index), kind, language, mode)),
      [Symbol.iterator]() { return this.tracks[Symbol.iterator](); },
    });
    function track(id: string, kind: string, language: string, initial: TextTrackMode) {
      let mode = initial;
      return {
        id, kind, language,
        get mode() { return mode; },
        set mode(next) { mode = next; list.dispatchEvent(new Event("change")); },
      };
    }
    vi.stubGlobal("document", {
      createElement: () => {
        const added = track("", "subtitles", "", "disabled");
        return { track: added, remove: () => list.tracks.splice(list.tracks.indexOf(added), 1) };
      },
    });
    const video = {
      textTracks: list, readyState: 4, HAVE_FUTURE_DATA: 3, HAVE_METADATA: 1,
      append: (node: { track: ReturnType<typeof track> }) => list.tracks.push(node.track),
    } as unknown as HTMLVideoElement;
    return { video, list, modes: () => list.tracks.map(track => track.mode) };
  }

  const subtitles: SubtitleTrackDto[] = ["en", "fr"].map((language, index) => ({
    id: language, language, label: language, format: "vtt", url: "", is_default: index === 0, is_forced: false, stream_index: index + 2,
  }));
  const attach = (video: HTMLVideoElement, selectedId?: string | null) => {
    const onSelection = vi.fn();
    attachVideoSubtitles(video, subtitles, {
      mediaFileId: "film", onError: vi.fn(), onSlow: vi.fn(), onSelection, selectedId, signal: new AbortController().signal,
    });
    return onSelection;
  };

  it.each([["fr", 1], [undefined, 0]])("shows and reads one track when Chromium adds another (saved: %s)", (saved, shown) => {
    const { video, list, modes } = player();
    const onSelection = attach(video, saved);
    const expected = [0, 1].map(index => index === shown ? "showing" : "disabled");
    expect(modes()).toEqual(expected);
    list.tracks[1 - shown]!.mode = "showing";
    expect(modes()).toEqual(expected);
    expect(getEmbeddedSubtitleVtt.mock.calls).toEqual([["film", shown + 2, expect.anything()]]);
    expect(onSelection).not.toHaveBeenCalled();
    // A caption menu turns the old track off before the new one on.
    list.tracks[shown]!.mode = "disabled";
    list.tracks[1 - shown]!.mode = "showing";
    expect(onSelection).toHaveBeenLastCalledWith(subtitles[1 - shown]!.language);
  });

  it("shows the saved language alone, even after WebKit turned on a forced track", () => {
    const { video, list, modes } = player(["subtitles", "en", "disabled"], ["forced", "en", "showing"], ["subtitles", "fr", "disabled"]);
    const onSelection = attach(video, "fr");
    expect(modes()).toEqual(["disabled", "disabled", "showing"]);
    expect(selectedSidecar(video)).toBe("fr");
    list.tracks[1]!.mode = "showing";
    expect(modes()).toEqual(["disabled", "disabled", "showing"]);
    expect(onSelection).not.toHaveBeenCalled();
    list.tracks[2]!.mode = "disabled";
    expect(onSelection).toHaveBeenLastCalledWith("off");
  });

  it("starts the default without a saved language and leaves forced captions alone when off", () => {
    const initial = player(["subtitles", "en", "disabled"], ["forced", "en", "disabled"], ["subtitles", "fr", "disabled"]);
    attach(initial.video);
    expect(initial.modes()).toEqual(["showing", "disabled", "disabled"]);
    const off = player(["subtitles", "en", "showing"], ["forced", "en", "showing"], ["subtitles", "fr", "disabled"]);
    attach(off.video, null);
    expect(off.modes()).toEqual(["disabled", "showing", "disabled"]);
  });
});
