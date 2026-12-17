/**
 * The arithmetic behind {@link Scrubber}: where a pointer lands on the bar, where a key moves
 * the playhead, and where chapter ticks sit. Kept apart so it can be tested without a DOM.
 */

/** How far an arrow key moves the playhead, and with Shift held. */
export const SCRUB_STEP_MS = 5_000;
export const SCRUB_BIG_STEP_MS = 30_000;

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** The fraction of the bar (0–1) under `clientX`, for a bar starting at `left` and `width` wide. */
export function scrubRatio(clientX: number, left: number, width: number): number {
  if (!(width > 0)) return 0;
  return clamp((clientX - left) / width, 0, 1);
}

/** The time (ms) under `clientX`, whole milliseconds. */
export function scrubTimeAt(clientX: number, left: number, width: number, durationMs: number): number {
  if (!(durationMs > 0)) return 0;
  return Math.round(scrubRatio(clientX, left, width) * durationMs);
}

/**
 * Where a key moves the playhead, or `null` for a key the bar doesn't use. Arrows move 5 s (30 s
 * with Shift), Page Up and Down a tenth of the length, Home and End to either end.
 */
export function scrubKeyTarget(
  key: string,
  positionMs: number,
  durationMs: number,
  shiftKey = false,
): number | null {
  if (!(durationMs > 0)) return null;
  const step = shiftKey ? SCRUB_BIG_STEP_MS : SCRUB_STEP_MS;
  const page = Math.max(step, Math.round(durationMs / 10));
  let target: number;
  switch (key) {
    case "ArrowRight":
    case "ArrowUp":
      target = positionMs + step;
      break;
    case "ArrowLeft":
    case "ArrowDown":
      target = positionMs - step;
      break;
    case "PageUp":
      target = positionMs + page;
      break;
    case "PageDown":
      target = positionMs - page;
      break;
    case "Home":
      target = 0;
      break;
    case "End":
      target = durationMs;
      break;
    default:
      return null;
  }
  return Math.round(clamp(target, 0, durationMs));
}

/** Tick positions (0–1) for the marks strictly inside the bar; one per distinct spot. */
export function markRatios(marks: readonly { atMs: number }[], durationMs: number): number[] {
  if (!(durationMs > 0)) return [];
  const out = new Set<number>();
  for (const m of marks) {
    if (m.atMs > 0 && m.atMs < durationMs) out.add(m.atMs / durationMs);
  }
  return [...out].sort((a, b) => a - b);
}

/** `m:ss`, or `h:mm:ss` past an hour. */
export function clockLabel(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}
