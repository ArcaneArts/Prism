import { describe, expect, it } from "vitest";
import { backdropFits } from "./heroArt";

describe("backdropFits", () => {
  it("takes a wide still that's big enough for the window", () => {
    expect(backdropFits(1280, 720, 1920)).toBe(true);
    expect(backdropFits(780, 439, 1920)).toBe(true);
    expect(backdropFits(3840, 2160, 1920)).toBe(true);
  });

  it("refuses a portrait poster served as a backdrop, and a thumbnail on a wide window", () => {
    expect(backdropFits(300, 450, 1920)).toBe(false);
    expect(backdropFits(600, 600, 1280)).toBe(false);
    expect(backdropFits(500, 281, 1920)).toBe(false);
  });

  it("asks less of a small window, but never more than 1280 px", () => {
    expect(backdropFits(500, 281, 1100)).toBe(true);
    expect(backdropFits(1280, 720, 5120)).toBe(true);
  });

  it("refuses an image that hasn't a size (failed to decode)", () => {
    expect(backdropFits(0, 0, 1280)).toBe(false);
  });
});
