import { describe, expect, it } from "vitest";
import { comicViews } from "./comicViews";

const none = () => false;

describe("comicViews", () => {
  it("shows one page at a time without spreads", () => {
    expect(comicViews(3, false, none)).toEqual([[0], [1], [2]]);
  });

  it("puts the cover alone, then pairs pages", () => {
    expect(comicViews(6, true, none)).toEqual([[0], [1, 2], [3, 4], [5]]);
  });

  it("keeps a double-page image alone and doesn't pair across it", () => {
    const wide = (i: number) => i === 4;
    expect(comicViews(8, true, wide)).toEqual([[0], [1, 2], [3], [4], [5, 6], [7]]);
  });

  it("handles an empty comic", () => {
    expect(comicViews(0, true, none)).toEqual([]);
  });
});
