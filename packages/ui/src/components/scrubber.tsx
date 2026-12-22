import * as React from "react";
import { cn } from "../lib/utils";
import { clockLabel, markRatios, scrubKeyTarget, scrubTimeAt } from "../lib/scrub";

/** A spot to tick on the bar: a chapter start, an intro or credits marker. */
export interface ScrubMark {
  atMs: number;
  label?: string;
}

export interface ScrubberProps {
  positionMs: number;
  durationMs: number;
  disabled?: boolean;
  /** Seeks: on release after a drag or a tap, and on each key press. */
  onSeek: (ms: number) => void;
  /** The time under the finger while dragging, then `null` once let go (for a clock elsewhere). */
  onScrub?: (ms: number | null) => void;
  /** Chapter starts and the like, shown as small gaps in the bar. */
  marks?: readonly ScrubMark[];
  /** What floats over the bar while hovering or dragging (a trickplay frame); the time by default. */
  renderPreview?: (timeMs: number) => React.ReactNode;
  /**
   * `line`: the audio bar's edge, a thin glowing line. `sheet`: Now Playing, with a track and a
   * knob. `overlay`: light on a dark video.
   */
  variant?: "line" | "sheet" | "overlay";
  label?: string;
  className?: string;
  "data-testid"?: string;
}

// The hit area is taller than the line, more so on phones; negative margins keep the layout.
const HIT = {
  line: "z-10 -my-[5px] h-4 max-sm:-my-[9px] max-sm:h-6",
  sheet: "h-5 max-sm:h-8",
  overlay: "h-6 max-sm:h-8",
} as const;
const TRACK = {
  line: "h-1.5 bg-tint-500/15 group-hover:h-2 group-data-[dragging=true]:h-2",
  sheet: "h-1.5 bg-foreground/15 group-hover:h-2 group-data-[dragging=true]:h-2",
  overlay: "h-1.5 bg-white/25 group-hover:h-2 group-data-[dragging=true]:h-2",
} as const;
const FILL = {
  line: "bg-tint-500 blur-[0.5px]",
  sheet: "bg-tint-500",
  overlay: "bg-primary",
} as const;
const TICK = {
  line: "bg-background",
  sheet: "bg-background",
  overlay: "bg-black/60",
} as const;

/**
 * One scrub bar for every player. Drag with a mouse, finger or pen (the playhead follows and a
 * preview shows the time or frame under it; it seeks on release), tap to jump, hover to preview,
 * or use the keyboard: arrows move 5 s (30 s with Shift), Page Up and Down a tenth, Home and End.
 */
export function Scrubber({
  positionMs,
  durationMs,
  disabled = false,
  onSeek,
  onScrub,
  marks = [],
  renderPreview,
  variant = "sheet",
  label = "Seek",
  className,
  "data-testid": testid,
}: ScrubberProps) {
  const ref = React.useRef<HTMLDivElement | null>(null);
  const previewRef = React.useRef<HTMLDivElement | null>(null);
  const [drag, setDrag] = React.useState<number | null>(null);
  const [hover, setHover] = React.useState<number | null>(null);
  const dragRef = React.useRef<number | null>(null);
  const ready = !disabled && durationMs > 0;

  const timeAt = (clientX: number) => {
    const rect = ref.current?.getBoundingClientRect();
    return rect ? scrubTimeAt(clientX, rect.left, rect.width, durationMs) : 0;
  };
  const moveDrag = (ms: number | null) => {
    dragRef.current = ms;
    setDrag(ms);
    onScrub?.(ms);
  };

  const shown = drag ?? Math.min(positionMs, durationMs);
  const pct = durationMs > 0 ? Math.min(100, Math.max(0, (shown / durationMs) * 100)) : 0;
  const previewMs = ready ? drag ?? hover : null;
  // Keep the preview inside the bar: its centre at least half its width from either end.
  let previewLeft = "0px";
  if (previewMs !== null && ready) {
    const width = ref.current?.getBoundingClientRect().width ?? 0;
    const half = (previewRef.current?.offsetWidth ?? 0) / 2;
    const x = (previewMs / durationMs) * width;
    previewLeft = `${width > 2 * half ? Math.min(width - half, Math.max(half, x)) : width / 2}px`;
  }

  return (
    <div
      ref={ref}
      role="slider"
      tabIndex={ready ? 0 : -1}
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={Math.round(durationMs / 1000)}
      aria-valuenow={Math.round(shown / 1000)}
      aria-valuetext={`${clockLabel(shown)} of ${clockLabel(durationMs)}`}
      aria-disabled={!ready || undefined}
      data-dragging={drag !== null}
      data-position-ms={Math.round(shown)}
      data-testid={testid}
      className={cn(
        "group relative flex w-full cursor-pointer touch-none select-none items-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-ring",
        HIT[variant],
        !ready && "cursor-default",
        className,
      )}
      onPointerDown={(e) => {
        if (!ready || (e.pointerType === "mouse" && e.button !== 0)) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture?.(e.pointerId);
        e.currentTarget.focus({ preventScroll: true });
        moveDrag(timeAt(e.clientX));
      }}
      onPointerMove={(e) => {
        if (!ready) return;
        if (dragRef.current !== null) moveDrag(timeAt(e.clientX));
        else if (e.pointerType === "mouse") setHover(timeAt(e.clientX));
      }}
      onPointerUp={(e) => {
        const at = dragRef.current;
        if (at === null) return;
        e.currentTarget.releasePointerCapture?.(e.pointerId);
        moveDrag(null);
        if (ready) onSeek(at);
      }}
      onPointerCancel={() => {
        if (dragRef.current !== null) moveDrag(null);
      }}
      onPointerLeave={() => setHover(null)}
      onKeyDown={(e) => {
        if (!ready) return;
        const target = scrubKeyTarget(e.key, shown, durationMs, e.shiftKey);
        if (target === null) return;
        e.preventDefault();
        onSeek(target);
      }}
    >
      <div className={cn("relative w-full rounded-full transition-[height]", TRACK[variant])}>
        {variant === "line" && (
          <span
            aria-hidden
            className="absolute inset-y-0 left-0 rounded-full bg-tint-500 opacity-70 blur-[3px]"
            style={{ width: `${pct}%` }}
          />
        )}
        <span
          aria-hidden
          className={cn("absolute inset-y-0 left-0 rounded-full", FILL[variant])}
          style={{ width: `${pct}%` }}
        />
        {markRatios(marks, durationMs).map((r) => (
          <span
            key={r}
            aria-hidden
            data-testid="scrub-mark"
            className={cn("absolute inset-y-0 w-[3px] -translate-x-1/2", TICK[variant])}
            style={{ left: `${r * 100}%` }}
          />
        ))}
        {durationMs > 0 && (
          <span
            aria-hidden
            className={cn(
              "absolute top-1/2 size-3 -translate-x-1/2 -translate-y-1/2 rounded-full bg-white shadow-md ring-1 ring-black/10 transition-transform",
              variant === "sheet"
                ? "group-data-[dragging=true]:scale-125"
                : "scale-0 group-hover:scale-100 group-focus-visible:scale-100 group-data-[dragging=true]:scale-125",
            )}
            style={{ left: `${pct}%` }}
          />
        )}
      </div>
      {previewMs !== null && ready && (
        <div
          ref={previewRef}
          className="pointer-events-none absolute bottom-full z-20 mb-2 -translate-x-1/2"
          style={{ left: previewLeft }}
          data-testid={testid ? `${testid}-preview` : undefined}
          data-time-ms={Math.round(previewMs)}
        >
          {renderPreview ? (
            renderPreview(previewMs)
          ) : (
            <div className="rounded-md bg-black/85 px-2 py-0.5 text-[11px] font-medium tabular-nums text-white shadow-lg">
              {clockLabel(previewMs)}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
