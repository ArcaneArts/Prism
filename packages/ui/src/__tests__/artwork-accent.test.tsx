import { describe, expect, it } from "vitest";
import { extractAccentFromPixels } from "../lib/useArtworkAccent";

function solid(r: number, g: number, b: number, count = 16): Uint8ClampedArray {
  const out = new Uint8ClampedArray(count * 4);
  for (let i = 0; i < count; i++) {
    out[i * 4] = r;
    out[i * 4 + 1] = g;
    out[i * 4 + 2] = b;
    out[i * 4 + 3] = 255;
  }
  return out;
}

describe("extractAccentFromPixels", () => {
  it("returns null for pure grayscale images so the music accent fallback applies", () => {
    expect(extractAccentFromPixels(solid(120, 120, 120))).toBeNull();
    expect(extractAccentFromPixels(solid(12, 12, 12))).toBeNull();
    expect(extractAccentFromPixels(solid(245, 245, 245))).toBeNull();
  });

  it("extracts a vibrant warm orange/red accent with readable foreground contrast", () => {
    const picked = extractAccentFromPixels(solid(220, 70, 40));
    expect(picked).not.toBeNull();
    expect(picked!.color).toMatch(/^#[0-9a-f]{6}$/);
    // Red channel should clearly dominate blue in the extracted accent.
    const r = parseInt(picked!.color.slice(1, 3), 16);
    const b = parseInt(picked!.color.slice(5, 7), 16);
    expect(r).toBeGreaterThan(b + 80);
  });

  it("picks the dominant chromatic hue over a dark neutral background", () => {
    const pixels = new Uint8ClampedArray(20 * 4);
    // 14 dark gray background pixels + 6 rich blue pixels.
    for (let i = 0; i < 20; i++) {
      const isBlue = i >= 14;
      pixels[i * 4] = isBlue ? 36 : 18;
      pixels[i * 4 + 1] = isBlue ? 115 : 18;
      pixels[i * 4 + 2] = isBlue ? 235 : 22;
      pixels[i * 4 + 3] = 255;
    }
    const picked = extractAccentFromPixels(pixels);
    expect(picked).not.toBeNull();
    const r = parseInt(picked!.color.slice(1, 3), 16);
    const b = parseInt(picked!.color.slice(5, 7), 16);
    expect(b).toBeGreaterThan(r + 80);
  });
});
