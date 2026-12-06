export interface TrickplayCue {
  readonly startMs: number;
  readonly endMs: number;
  readonly spriteUrl: string;
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

function parseVttTimestampMs(raw: string): number | null {
  const parts = raw.trim().split(":");
  if (parts.length !== 2 && parts.length !== 3) return null;
  const nums = parts.map((p) => Number(p));
  if (nums.some((n) => !Number.isFinite(n) || n < 0)) return null;
  if (parts.length === 3) {
    const [h, m, s] = nums as [number, number, number];
    return Math.round(((h * 60 + m) * 60 + s) * 1000);
  }
  const [m, s] = nums as [number, number];
  return Math.round((m * 60 + s) * 1000);
}

/**
 * Parses a trickplay WebVTT file (`00:00:00.000 --> 00:00:05.000` followed by
 * `<sprite_url>#xywh=x,y,w,h`) into sorted timeline cues.
 */
export function parseTrickplayVtt(
  vttText: string,
  resolveUrl: (raw: string) => string = (u) => u,
): TrickplayCue[] {
  const lines = vttText.replace(/\r\n?/g, "\n").split("\n");
  const cues: TrickplayCue[] = [];

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]?.trim() ?? "";
    if (!line.includes("-->")) continue;
    const [rawStart, rawEndRest] = line.split("-->");
    if (!rawStart || !rawEndRest) continue;
    const rawEnd = rawEndRest.trim().split(/\s+/)[0] ?? "";
    const startMs = parseVttTimestampMs(rawStart);
    const endMs = parseVttTimestampMs(rawEnd);
    if (startMs === null || endMs === null || endMs < startMs) continue;

    // Payload sits on the next non-empty line until a blank line.
    let payload = "";
    for (let j = i + 1; j < lines.length; j++) {
      const next = lines[j]?.trim() ?? "";
      if (!next) {
        i = j;
        break;
      }
      if (!payload) payload = next;
      i = j;
    }
    if (!payload) continue;

    const hashIdx = payload.indexOf("#xywh=");
    if (hashIdx < 0) continue;
    const rawSprite = payload.slice(0, hashIdx).trim();
    const coords = payload
      .slice(hashIdx + "#xywh=".length)
      .split(",")
      .map((n) => Number(n.trim()));
    if (coords.length !== 4 || coords.some((n) => !Number.isFinite(n) || n < 0)) continue;
    const [x, y, w, h] = coords as [number, number, number, number];
    if (w <= 0 || h <= 0) continue;

    cues.push({
      startMs,
      endMs,
      spriteUrl: rawSprite ? resolveUrl(rawSprite) : "",
      x,
      y,
      w,
      h,
    });
  }

  cues.sort((a, b) => a.startMs - b.startMs);
  return cues;
}

/** Finds the trickplay cue covering `timeMs` (clamping to the nearest valid cue at boundaries). */
export function findTrickplayCue(
  cues: readonly TrickplayCue[],
  timeMs: number,
): TrickplayCue | null {
  if (cues.length === 0 || !Number.isFinite(timeMs) || timeMs < 0) return null;
  let lo = 0;
  let hi = cues.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const cue = cues[mid]!;
    if (timeMs < cue.startMs) {
      hi = mid - 1;
    } else if (timeMs >= cue.endMs) {
      lo = mid + 1;
    } else {
      return cue;
    }
  }
  if (lo >= cues.length) return cues[cues.length - 1] ?? null;
  return cues[lo] ?? cues[0] ?? null;
}
