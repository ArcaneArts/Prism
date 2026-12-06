import { describe, expect, it } from "vitest";
import { pickSpatialTarget, type Box } from "./spatialNav";

const box = (left: number, top: number, w = 160, h = 240): Box => ({
  left,
  top,
  right: left + w,
  bottom: top + h,
});

describe("pickSpatialTarget", () => {
  it("moves across a horizontal shelf and steps down to the matching column below", () => {
    const row1 = [box(40, 120), box(220, 120), box(400, 120)];
    const row2 = [box(40, 420), box(220, 420), box(400, 420)];
    const all = [...row1, ...row2];

    expect(pickSpatialTarget(row1[0]!, all, "right")).toBe(1);
    expect(pickSpatialTarget(row1[1]!, all, "right")).toBe(2);
    expect(pickSpatialTarget(row1[2]!, all, "left")).toBe(1);
    expect(pickSpatialTarget(row1[1]!, all, "down")).toBe(4);
    expect(pickSpatialTarget(row2[2]!, all, "up")).toBe(2);
    expect(pickSpatialTarget(row1[0]!, all, "left")).toBe(-1);
  });
});
