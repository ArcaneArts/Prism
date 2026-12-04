import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { BAR_TINT, BarBlur, EDGE_BLUR, ProgressiveBlur, progressiveBlurLayers } from "../components/progressive-blur";

afterEach(cleanup);

describe("progressiveBlurLayers", () => {
  it("grows the radius layer by layer up to maxBlur", () => {
    const layers = progressiveBlurLayers({ layers: 8, maxBlur: 16, curve: 2 });
    expect(layers).toHaveLength(8);
    const radii = layers.map((l) => l.radius);
    expect([...radii].sort((a, b) => a - b)).toEqual(radii);
    expect(radii.at(-1)).toBe(16);
    expect(radii[0]).toBe(0.25);
  });

  it("makes each stronger layer cover less, so neighbours crossfade instead of the blur", () => {
    const layers = progressiveBlurLayers({ layers: 4, direction: "down", fade: "100%" });
    expect(layers.map((l) => l.mask)).toEqual([
      "linear-gradient(to bottom, black 75%, transparent 100%)",
      "linear-gradient(to bottom, black 50%, transparent 75%)",
      "linear-gradient(to bottom, black 25%, transparent 50%)",
      "linear-gradient(to bottom, black 0%, transparent 25%)",
    ]);
  });

  it("confines the fade to the last `fade` length of the element", () => {
    const [weakest, , strongest] = progressiveBlurLayers({ layers: 3, fade: "3rem", direction: "up" });
    expect(weakest!.mask).toMatch(/^linear-gradient\(to top, black calc\(100% - 3rem \* 0\.3333\), transparent calc\(100% - 3rem \* 0\)\)$/);
    expect(strongest!.mask).toBe("linear-gradient(to top, black calc(100% - 3rem * 1), transparent calc(100% - 3rem * 0.6667))");
  });
});

describe("locked defaults", () => {
  it("are the tuned edge blur", () => {
    expect(EDGE_BLUR).toEqual({ direction: "down", maxBlur: 16, layers: 8, curve: 2, fade: "3rem" });
    expect(BAR_TINT).toBe("color-mix(in oklab, var(--color-background) 85%, transparent)");
    expect(progressiveBlurLayers().map((l) => l.radius)).toEqual([0.25, 1, 2.25, 4, 6.25, 9, 12.25, 16]);
    expect(progressiveBlurLayers()[0]!.mask).toBe(
      "linear-gradient(to bottom, black calc(100% - 3rem * 0.125), transparent calc(100% - 3rem * 0))",
    );
  });
});

describe("BarBlur", () => {
  it("overhangs the bar by the fade length only when asked", () => {
    const { container, rerender } = render(<BarBlur overhang={false} />);
    const el = () => container.firstElementChild as HTMLElement;
    expect(el().style.height).toBe("100%");
    expect(el().className).toContain("top-0");
    rerender(<BarBlur edge="top" />);
    expect(el().style.height).toBe("calc(100% + 3rem)");
    expect(el().className).toContain("bottom-0");
  });

  it("without a taper is one full-strength layer filling the bar, even when asked to overhang", () => {
    const { container } = render(<BarBlur edge="top" taper={false} overhang />);
    const root = container.firstElementChild as HTMLElement;
    expect(root.style.height).toBe("100%");
    const [layer, tint] = Array.from(root.children) as HTMLElement[];
    expect(root.children).toHaveLength(2);
    expect(layer!.style.backdropFilter).toBe(`blur(${EDGE_BLUR.maxBlur}px)`);
    // Every mask and tint stop sits at the weak edge, so the whole bar is full blur and full tint.
    expect(layer!.style.maskImage).toContain("black calc(100% - 0px * 1), transparent calc(100% - 0px * 0)");
    expect(tint!.style.backgroundImage).toContain("85%");
  });
});

describe("ProgressiveBlur", () => {
  it("renders one backdrop-blurred layer per step plus the tint, without catching pointer events", () => {
    const { container } = render(<ProgressiveBlur layers={5} tint="black" data-testid="pb" />);
    const root = container.firstElementChild as HTMLElement;
    expect(root.className).toContain("pointer-events-none");
    expect(root.getAttribute("aria-hidden")).toBe("true");
    expect(root.children).toHaveLength(6);
  });
});
