import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/react";
import { ProgressiveBlur, progressiveBlurLayers } from "../components/progressive-blur";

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
    const layers = progressiveBlurLayers({ layers: 4, direction: "down" });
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

describe("ProgressiveBlur", () => {
  it("renders one backdrop-blurred layer per step plus the tint, without catching pointer events", () => {
    const { container } = render(<ProgressiveBlur layers={5} tint="black" data-testid="pb" />);
    const root = container.firstElementChild as HTMLElement;
    expect(root.className).toContain("pointer-events-none");
    expect(root.getAttribute("aria-hidden")).toBe("true");
    expect(root.children).toHaveLength(6);
  });
});
