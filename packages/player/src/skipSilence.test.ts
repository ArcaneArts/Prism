import { describe, expect, it } from "vitest";
import { SilenceSkipper, computeRmsDb } from "./skipSilence";

describe("skipSilence", () => {
  it("computes RMS dB accurately for silence and full-scale tones", () => {
    const silence = new Float32Array(256);
    expect(computeRmsDb(silence)).toBeLessThan(-100);

    const tone = new Float32Array(256);
    for (let i = 0; i < tone.length; i++) tone[i] = Math.sin((i / 16) * Math.PI * 2) * 0.5;
    const db = computeRmsDb(tone);
    expect(db).toBeGreaterThan(-12);
    expect(db).toBeLessThan(-6);
  });

  it("accelerates after sustained silence and snaps back with hysteresis on speech", () => {
    const skipper = new SilenceSkipper({ enterDb: -36, exitDb: -30, minSilenceMs: 200, boostFactor: 2, maxBoostRate: 3.5 });

    // Brief pause (< 200ms) stays at base speed.
    expect(skipper.step(-50, 100, 1.5, true)).toBe(1.5);
    expect(skipper.isSkipping).toBe(false);

    // Sustained silence crosses 200ms -> boosts to 3.0x (1.5 * 2).
    expect(skipper.step(-50, 120, 1.5, true)).toBe(3.0);
    expect(skipper.isSkipping).toBe(true);

    // Noise inside hysteresis band (-33 dB) stays skipping.
    expect(skipper.step(-33, 50, 1.5, true)).toBe(3.0);
    expect(skipper.isSkipping).toBe(true);

    // Speech resumes (-15 dB >= -30 dB) -> immediately back to 1.5x.
    expect(skipper.step(-15, 50, 1.5, true)).toBe(1.5);
    expect(skipper.isSkipping).toBe(false);

    // Disabling resets cleanly.
    skipper.step(-50, 300, 1.5, true);
    expect(skipper.isSkipping).toBe(true);
    expect(skipper.step(-50, 50, 1.5, false)).toBe(1.5);
    expect(skipper.isSkipping).toBe(false);
  });
});
