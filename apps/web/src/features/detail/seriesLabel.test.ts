import { describe, expect, it } from "vitest";
import { seriesLabel } from "./seriesLabel";

describe("seriesLabel", () => {
  it("names the series and the book's place in it", () => {
    expect(seriesLabel("Mistborn", 1)).toBe("Mistborn, Book 1");
    expect(seriesLabel("The Expanse", 2.5)).toBe("The Expanse, Book 2.5");
  });

  it("leaves out a place it doesn't know", () => {
    expect(seriesLabel("Middle-earth", 0)).toBe("Middle-earth");
    expect(seriesLabel("Discworld", null)).toBe("Discworld");
    expect(seriesLabel("  ", 1)).toBeNull();
    expect(seriesLabel(undefined, 3)).toBeNull();
  });
});
