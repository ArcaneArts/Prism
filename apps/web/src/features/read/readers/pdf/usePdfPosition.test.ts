import { describe, expect, it, vi } from "vitest";
import { pageOffset } from "./usePdfPosition";

vi.mock("../../../../lib/progressSync", () => ({}));
vi.mock("../../../../lib/store", () => ({}));

describe("PDF reading position", () => {
  it("restores the same fraction of a page at a different zoom", () => {
    const offset = pageOffset({ page_number: 7, total_pages: 21, scroll_pct: Math.fround(6.25 / 21) });
    expect(offset * 1200).toBeCloseTo(300);
  });

  it("starts at the top for older locators, missing data and offsets outside the page", () => {
    expect(pageOffset(null)).toBe(0);
    expect(pageOffset({ page_number: 2 })).toBe(0);
    for (const pct of [Math.fround(2 / 7), 0, 0.5, NaN]) {
      expect(pageOffset({ page_number: 2, total_pages: 7, scroll_pct: pct })).toBe(0);
    }
  });
});
