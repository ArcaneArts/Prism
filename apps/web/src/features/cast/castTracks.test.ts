import { describe, expect, it } from "vitest";
import type { SubtitleTrackDto } from "@prism/api-client";
import { buildCastTracks, parseReceiverMessage, receiverStatusText } from "./castTracks";

class Track {
  trackContentId?: string;
  trackContentType?: string;
  subtype?: string;
  name?: string;
  language?: string;
  constructor(
    public trackId: number,
    public type: string,
  ) {}
}
const cc = {
  media: {
    Track,
    TrackType: { TEXT: "TEXT" },
    TextTrackType: { SUBTITLES: "SUBTITLES" },
  },
} as unknown as Parameters<typeof buildCastTracks>[1];

const sub = (over: Partial<SubtitleTrackDto>): SubtitleTrackDto => ({
  id: "s",
  label: "English",
  language: "en",
  format: "vtt",
  url: "http://w/api/v1/cast/subtitles/tok/s",
  is_default: false,
  is_forced: false,
  ...over,
});

describe("buildCastTracks", () => {
  it("makes WebVTT text tracks numbered from 1", () => {
    const out = buildCastTracks([sub({ label: "English" }), sub({ label: "Deutsch", language: null, url: "u2" })], cc);
    expect(out.tracks).toHaveLength(2);
    expect(out.tracks[0]).toMatchObject({
      trackId: 1,
      type: "TEXT",
      subtype: "SUBTITLES",
      trackContentType: "text/vtt",
      trackContentId: "http://w/api/v1/cast/subtitles/tok/s",
      name: "English",
      language: "en",
    });
    expect(out.tracks[1]!.language).toBeUndefined();
    expect(out.choices).toEqual([
      { trackId: 1, label: "English" },
      { trackId: 2, label: "Deutsch" },
    ]);
    expect(out.activeTrackId).toBeNull();
  });

  it("turns on a forced track before the default one", () => {
    expect(buildCastTracks([sub({ is_default: true }), sub({ is_forced: true })], cc).activeTrackId).toBe(2);
    expect(buildCastTracks([sub({}), sub({ is_default: true })], cc).activeTrackId).toBe(2);
    const embedded = sub({ is_forced: true, stream_index: 4 });
    expect(buildCastTracks([embedded, sub({ is_default: true })], cc).activeTrackId).toBe(2);
    expect(buildCastTracks([sub({}), { ...embedded, is_default: true }], cc).activeTrackId).toBe(2);
  });

  it("is empty without subtitles", () => {
    expect(buildCastTracks([], cc)).toEqual({ tracks: [], choices: [], activeTrackId: null });
  });
});

describe("parseReceiverMessage", () => {
  it("reads status messages", () => {
    expect(parseReceiverMessage('{"type":"status","mode":"direct-encrypted","note":null}')).toEqual({
      mode: "direct-encrypted",
      note: null,
    });
    expect(parseReceiverMessage('{"type":"status","mode":"error","note":"Playback failed (CAF 104)"}')).toEqual({
      mode: "error",
      note: "Playback failed (CAF 104)",
    });
  });

  it("ignores anything else", () => {
    expect(parseReceiverMessage("not json")).toBeNull();
    expect(parseReceiverMessage('{"type":"hello"}')).toBeNull();
    expect(parseReceiverMessage('{"type":"status","mode":"warp"}')).toBeNull();
    expect(parseReceiverMessage("null")).toBeNull();
  });
});

describe("receiverStatusText", () => {
  it("says where the TV reads from, with the fallback reason", () => {
    expect(receiverStatusText({ mode: "direct-encrypted", note: null })).toBe(
      "Decrypting on the TV, straight from storage",
    );
    expect(receiverStatusText({ mode: "worker", note: "The direct copy failed to play" })).toBe(
      "Streaming through your Prism server. The direct copy failed to play",
    );
    expect(receiverStatusText({ mode: "error", note: "Playback failed (CAF 104)" })).toBe("Playback failed (CAF 104)");
    expect(receiverStatusText({ mode: "error", note: null })).toBe("Playback failed on the TV");
  });
});
