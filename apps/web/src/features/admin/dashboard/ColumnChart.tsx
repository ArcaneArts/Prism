import { useLayoutEffect, useRef, useState } from "react";
import { cn } from "@prism/ui";

export interface ChartSeries {
  label: string;
  /** A CSS color, normally a `--viz-*` token. */
  color: string;
}

export interface ChartColumn {
  at: string;
  /** One value per series, stacked bottom-up in series order. */
  values: number[];
}

const HEIGHT = 180;
const PAD = { top: 8, right: 4, bottom: 22, left: 52 };
const BAR_MAX = 24;
const GAP = 2;
const RADIUS = 4;

/** 1, 2 or 5 times a power of ten at or above `v`, for a clean top gridline. */
function niceCeil(v: number): number {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  const n = v / p;
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 5 ? 5 : 10) * p;
}

/** A bar with a rounded top and a square foot. */
function barPath(x: number, y: number, w: number, h: number, round: boolean): string {
  const r = round ? Math.min(RADIUS, w / 2, h) : 0;
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`;
}

/**
 * Stacked columns over time on one axis: thin bars with 4px rounded tops, a 2px gap between
 * stacked parts, hairline gridlines, and a tooltip for the column under the pointer (or keyboard
 * focus). A table of the same numbers sits underneath for screen readers.
 */
export function ColumnChart({
  columns,
  series,
  format,
  tick,
  label,
  testid,
  empty = "Nothing in this range.",
}: {
  columns: ChartColumn[];
  series: ChartSeries[];
  /** A value as shown on the axis and in the tooltip. */
  format: (v: number) => string;
  /** A column's date as shown under it and in the tooltip. */
  tick: (at: string, long?: boolean) => string;
  label: string;
  testid: string;
  /** Shown over the baseline when every column is zero, instead of a scale made up for no data. */
  empty?: string;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [hover, setHover] = useState<number | null>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setWidth(Math.floor(e!.contentRect.width)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const totals = columns.map((c) => c.values.reduce((a, b) => a + b, 0));
  const top = niceCeil(Math.max(0, ...totals));
  const isEmpty = totals.every((t) => t === 0);
  const plotW = Math.max(0, width - PAD.left - PAD.right);
  const plotH = HEIGHT - PAD.top - PAD.bottom;
  const band = columns.length ? plotW / columns.length : 0;
  const barW = Math.max(2, Math.min(BAR_MAX, band * 0.62));
  const y = (v: number) => PAD.top + plotH - (v / top) * plotH;
  // Labels under every few columns so they never collide.
  const every = Math.max(1, Math.ceil(columns.length / Math.max(1, Math.floor(plotW / 64))));
  const shown = hover !== null ? columns[hover] : null;

  return (
    <figure className="relative" data-testid={testid}>
      <div ref={box} className="relative w-full" style={{ height: HEIGHT }} onPointerLeave={() => setHover(null)}>
        {width > 0 && isEmpty && (
          <p className="absolute inset-x-0 top-0 flex items-center justify-center text-sm text-muted-foreground" style={{ bottom: PAD.bottom }} data-testid={`${testid}-empty`}>
            {empty}
          </p>
        )}
        {width > 0 && (
          <svg width={width} height={HEIGHT} role="img" aria-label={label} className="block overflow-visible">
            {(isEmpty ? [0] : [0, 0.5, 1]).map((f) => (
              <g key={f}>
                <line x1={PAD.left} x2={width - PAD.right} y1={y(top * f)} y2={y(top * f)} stroke="var(--viz-grid)" strokeWidth={1} />
                <text x={PAD.left - 8} y={y(top * f)} dy="0.32em" textAnchor="end" className="fill-[var(--color-muted-foreground)] text-[11px] tabular-nums">
                  {format(top * f)}
                </text>
              </g>
            ))}
            {columns.map((c, i) => {
              const x = PAD.left + i * band + (band - barW) / 2;
              let base = 0;
              const last = c.values.reduce((k, v, j) => (v > 0 ? j : k), -1);
              return (
                <g key={c.at} opacity={hover === null || hover === i ? 1 : 0.45} className="transition-opacity duration-150">
                  {c.values.map((v, j) => {
                    if (v <= 0) return null;
                    // A part stacked on another starts 2px above it; tiny values still show a sliver.
                    const bottom = y(base) - (base > 0 ? GAP : 0);
                    base += v;
                    const h = Math.max(1, bottom - y(base));
                    return <path key={j} d={barPath(x, bottom - h, barW, h, j === last)} fill={series[j]!.color} />;
                  })}
                  {i % every === 0 && (
                    <text x={x + barW / 2} y={HEIGHT - 6} textAnchor="middle" className="fill-[var(--color-muted-foreground)] text-[11px]">
                      {tick(c.at)}
                    </text>
                  )}
                  <rect
                    x={PAD.left + i * band}
                    y={PAD.top}
                    width={band}
                    height={plotH}
                    fill="transparent"
                    tabIndex={0}
                    aria-label={`${tick(c.at, true)}: ${series.map((s, j) => `${s.label} ${format(c.values[j] ?? 0)}`).join(", ")}`}
                    onPointerEnter={() => setHover(i)}
                    onFocus={() => setHover(i)}
                    onBlur={() => setHover(null)}
                    className="outline-none"
                  />
                </g>
              );
            })}
          </svg>
        )}
        {shown && hover !== null && (
          <div
            className="pointer-events-none absolute z-10 min-w-36 -translate-x-1/2 rounded-lg bg-surface/95 px-3 py-2 text-xs shadow-lg ring-1 ring-wash/10 backdrop-blur"
            style={{
              left: Math.min(Math.max(PAD.left + (hover + 0.5) * band, 80), width - 80),
              top: 0,
            }}
            data-testid={`${testid}-tooltip`}
          >
            <div className="mb-1 font-medium">{tick(shown.at, true)}</div>
            {series.map((s, j) => (
              <div key={s.label} className="flex items-center justify-between gap-4">
                <span className="flex items-center gap-1.5 text-muted-foreground">
                  <span className="size-2 rounded-full" style={{ background: s.color }} />
                  {s.label}
                </span>
                <span className="tabular-nums">{format(shown.values[j] ?? 0)}</span>
              </div>
            ))}
          </div>
        )}
      </div>
      {series.length > 1 && (
        <figcaption className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
          {series.map((s) => (
            <span key={s.label} className="flex items-center gap-1.5">
              <span className="size-2 rounded-full" style={{ background: s.color }} />
              {s.label}
            </span>
          ))}
        </figcaption>
      )}
      <table className="sr-only">
        <caption>{label}</caption>
        <thead>
          <tr>
            <th>When</th>
            {series.map((s) => (
              <th key={s.label}>{s.label}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {columns.map((c) => (
            <tr key={c.at}>
              <td>{tick(c.at, true)}</td>
              {c.values.map((v, j) => (
                <td key={j}>{format(v)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </figure>
  );
}

/** A flat row's share of the whole, as a thin bar under its label. */
export function ShareBar({ value, max, color = "var(--viz-1)", className }: { value: number; max: number; color?: string; className?: string }) {
  const pct = max > 0 ? Math.max(1.5, (value / max) * 100) : 0;
  return (
    <div className={cn("h-1.5 w-full overflow-hidden rounded-full bg-[var(--viz-grid)]", className)} aria-hidden>
      <div className="h-full rounded-full" style={{ width: `${pct}%`, background: color }} />
    </div>
  );
}
