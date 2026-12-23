import { expect, it } from "vitest";
import { fitScale } from "./usePdfLayout";

const portrait = { width: 600, height: 800 };
const landscape = { width: 800, height: 600 };

it("fits the real width even below the old phone minimum", () => {
  const pane = { width: 300, height: 250 };
  expect(fitScale("width", pane, [landscape])).toBe(0.375);
  expect(fitScale("page", pane, [portrait])).toBe(0.3125);
});

it("accounts for the gap and the taller page of a mixed spread", () => {
  const pane = { width: 716, height: 320 };
  expect(fitScale("width", pane, [landscape, portrait])).toBe(0.5);
  expect(fitScale("page", pane, [landscape, portrait])).toBe(0.4);
});

it("waits for the reading pane and leaves manual zoom alone", () => {
  expect(fitScale("page", { width: 0, height: 0 }, [portrait])).toBeNull();
  expect(fitScale("width", portrait, [])).toBeNull();
  expect(fitScale(1.25, landscape, [portrait])).toBe(1.25);
});
