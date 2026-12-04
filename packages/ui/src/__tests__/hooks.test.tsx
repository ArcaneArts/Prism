import { afterEach, describe, expect, it } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";
import { useContentBelow } from "../lib/hooks";

afterEach(cleanup);

/** jsdom has no layout: fake the page height, viewport height and scroll position. */
function setPage({ height, viewport, scrollY }: { height: number; viewport: number; scrollY: number }) {
  Object.defineProperty(document.documentElement, "scrollHeight", { configurable: true, value: height });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: viewport });
  Object.defineProperty(window, "scrollY", { configurable: true, value: scrollY });
}

describe("useContentBelow", () => {
  it("is true while content continues past the bottom of the viewport", () => {
    setPage({ height: 2000, viewport: 800, scrollY: 0 });
    const { result } = renderHook(() => useContentBelow());
    expect(result.current).toBe(true);
  });

  it("turns false once scrolled to the end, and back on scrolling up", () => {
    setPage({ height: 2000, viewport: 800, scrollY: 0 });
    const { result } = renderHook(() => useContentBelow());
    act(() => {
      setPage({ height: 2000, viewport: 800, scrollY: 1200 });
      window.dispatchEvent(new Event("scroll"));
    });
    expect(result.current).toBe(false);
    act(() => {
      setPage({ height: 2000, viewport: 800, scrollY: 900 });
      window.dispatchEvent(new Event("scroll"));
    });
    expect(result.current).toBe(true);
  });

  it("is false when the page fits in the viewport", () => {
    setPage({ height: 600, viewport: 800, scrollY: 0 });
    const { result } = renderHook(() => useContentBelow());
    expect(result.current).toBe(false);
  });

  it("re-measures on resize", () => {
    setPage({ height: 2000, viewport: 800, scrollY: 1200 });
    const { result } = renderHook(() => useContentBelow());
    expect(result.current).toBe(false);
    act(() => {
      setPage({ height: 2000, viewport: 600, scrollY: 1200 });
      window.dispatchEvent(new Event("resize"));
    });
    expect(result.current).toBe(true);
  });
});
