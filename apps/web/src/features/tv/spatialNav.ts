export type SpatialDirection = "left" | "right" | "up" | "down";

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

function center(b: Box): { x: number; y: number } {
  return { x: (b.left + b.right) / 2, y: (b.top + b.bottom) / 2 };
}

function verticalOverlap(a: Box, b: Box): number {
  return Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
}

/**
 * Picks the best D-pad neighbor in `dir` from `origin` among `candidates` (returns its index, or
 * `-1` when nothing lies in that direction).
 *
 * Horizontal moves stay on the current shelf/row whenever any candidate overlaps vertically;
 * vertical moves step to the nearest row above/below and pick the closest horizontal column.
 */
export function pickSpatialTarget(origin: Box, candidates: readonly Box[], dir: SpatialDirection): number {
  const oc = center(origin);

  if (dir === "left" || dir === "right") {
    let bestSameRowIdx = -1;
    let bestSameRowScore = Number.POSITIVE_INFINITY;
    let bestAnyIdx = -1;
    let bestAnyScore = Number.POSITIVE_INFINITY;

    for (let i = 0; i < candidates.length; i++) {
      const c = candidates[i]!;
      const cc = center(c);
      const dx = dir === "right" ? cc.x - oc.x : oc.x - cc.x;
      if (dx <= 4) continue;
      const dy = Math.abs(cc.y - oc.y);
      const overlap = verticalOverlap(origin, c);
      if (overlap > 4) {
        const score = dx + dy * 0.5;
        if (score < bestSameRowScore) {
          bestSameRowScore = score;
          bestSameRowIdx = i;
        }
      } else if (dy <= 120) {
        const score = dx + dy * 6;
        if (score < bestAnyScore) {
          bestAnyScore = score;
          bestAnyIdx = i;
        }
      }
    }
    return bestSameRowIdx !== -1 ? bestSameRowIdx : bestAnyIdx;
  }

  let bestIdx = -1;
  let bestScore = Number.POSITIVE_INFINITY;
  for (let i = 0; i < candidates.length; i++) {
    const c = candidates[i]!;
    const cc = center(c);
    const dy = dir === "down" ? cc.y - oc.y : oc.y - cc.y;
    if (dy <= 8) continue;
    // Avoid jumping laterally inside the same row when pressing up/down.
    if (verticalOverlap(origin, c) > (origin.bottom - origin.top) * 0.5) continue;
    const dx = Math.abs(cc.x - oc.x);
    const score = dy * 2.5 + dx;
    if (score < bestScore) {
      bestScore = score;
      bestIdx = i;
    }
  }
  return bestIdx;
}
