import { describe, expect, it } from "vitest";
import { audioLabels } from "./VideoTrackControls";

describe("audio track labels", () => {
  it("distinguishes matching labels even when the default isn't first", () => {
    const shared = { title: "Commentary", codec: "aac", channels: 2 };
    expect(audioLabels([
      { ...shared, index: 2, is_default: false },
      { ...shared, index: 5, is_default: true },
    ])).toEqual([
      "Track 1 · Commentary · AAC · Stereo",
      "Track 2 · Commentary · AAC · Stereo · Default",
    ]);
  });

  it("labels untagged tracks and tolerates malformed language tags", () => {
    expect(audioLabels([
      { index: 1, language: "und", is_default: true, channels: 1 },
      { index: 4, language: "not_a_tag", is_default: false, channels: 6 },
      { index: 7, is_default: false },
    ])).toEqual(["Track 1 · Mono · Default", "not_a_tag · 6 ch", "Track 3"]);
  });
});
