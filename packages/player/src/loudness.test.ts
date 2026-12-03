import { describe, expect, it } from "vitest";
import { dbToLinear, normalizationGainDb } from "./loudness";

const tags = (track: number | null, album: number | null, peak: number | null = null) => ({
  method: "tags",
  track_gain_db: track,
  album_gain_db: album,
  integrated_lufs: null,
  true_peak_dbtp: peak,
});

describe("normalizationGainDb", () => {
  it("picks track or album gain and falls back to track gain", () => {
    expect(normalizationGainDb(tags(-4, -6), "track")).toBe(-4);
    expect(normalizationGainDb(tags(-4, -6), "album")).toBe(-6);
    expect(normalizationGainDb(tags(-4, null), "album")).toBe(-4);
    expect(normalizationGainDb(tags(-4, -6), "off")).toBe(0);
    expect(normalizationGainDb(null, "track")).toBe(0);
    expect(normalizationGainDb(tags(null, null), "track")).toBe(0);
  });

  it("limits boosts to keep the true peak under -1 dBTP and caps extreme boosts", () => {
    expect(normalizationGainDb(tags(12, null, -30), "track")).toBe(12);
    expect(normalizationGainDb(tags(12, null, -6), "track")).toBe(5);
    expect(normalizationGainDb(tags(12, null, 0.5), "track")).toBe(0);
    expect(normalizationGainDb(tags(40, null, null), "track")).toBe(15);
    // Attenuation is never limited by the peak.
    expect(normalizationGainDb(tags(-8, null, 2), "track")).toBe(-8);
  });

  it("converts dB to linear amplitude", () => {
    expect(dbToLinear(0)).toBe(1);
    expect(dbToLinear(-6)).toBeCloseTo(0.501, 3);
    expect(dbToLinear(20)).toBeCloseTo(10, 6);
  });
});
