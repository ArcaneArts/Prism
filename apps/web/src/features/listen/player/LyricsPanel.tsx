import { useMemo } from "react";
import { findActiveLyricIndex, parseLrcLyrics } from "@prism/player";
import { cn } from "@prism/ui";

/**
 * Synced `.lrc` lyrics. Lines are plain text, not list tiles: they're read as a block, and the
 * current line is marked by color alone. Clicking a line seeks to it. Lyrics found online say
 * where they came from.
 */
export function LyricsPanel({
  lrc,
  source,
  positionMs,
  onSeek,
}: {
  lrc: string | null;
  source?: string | null;
  positionMs: number;
  onSeek: (ms: number) => void;
}) {
  const lines = useMemo(() => (lrc ? parseLrcLyrics(lrc) : []), [lrc]);
  const active = useMemo(() => findActiveLyricIndex(lines, positionMs), [lines, positionMs]);
  if (lines.length === 0) return null;
  return (
    <section className="space-y-1" data-testid="synced-lyrics-panel">
      <h2 className="flex min-h-8 items-center text-xs font-medium uppercase tracking-wide text-muted-foreground">Lyrics</h2>
      <div className="max-h-72 space-y-1.5 overflow-y-auto">
        {lines.map((line, i) => (
          <button
            key={`${line.timeMs}-${i}`}
            type="button"
            onClick={() => onSeek(line.timeMs)}
            aria-current={i === active ? "true" : undefined}
            className={cn(
              "block w-full rounded text-left text-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
              i === active ? "font-semibold text-tint-300" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {line.text}
          </button>
        ))}
      </div>
      {source === "lrclib" && (
        <p className="pt-1 text-xs text-muted-foreground" data-testid="lyrics-source">
          Lyrics from LRCLIB
        </p>
      )}
    </section>
  );
}
