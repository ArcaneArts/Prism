import * as React from "react";
import { cn } from "../lib/utils";

/** Side the blur fades out towards (the weak edge). */
export type BlurFadeDirection = "down" | "up" | "left" | "right";

const GRADIENT_DIR: Record<BlurFadeDirection, string> = {
  down: "to bottom",
  up: "to top",
  left: "to left",
  right: "to right",
};

/**
 * The locked-in edge blur. Every edge blur in Prism uses these unless a case has a measured reason
 * not to; tuned side by side in headless Chromium against a single masked blur (see
 * docs/EDGE_BLUR.md).
 *
 * - `maxBlur` 16px at the strong edge.
 * - `layers` 8 → radii 0.25, 1, 2.25, 4, 6.25, 9, 12.25, 16 px.
 * - `curve` 2 (quadratic): stays strong near the bar, spends the tail on fine radii.
 * - `fade` 3rem: the taper length. 2.5rem read as abrupt; 4rem with curve 1.5 or 24px smeared.
 */
export const EDGE_BLUR = {
  direction: "down",
  maxBlur: 16,
  layers: 8,
  curve: 2,
  fade: "3rem",
} as const satisfies {
  direction: BlurFadeDirection;
  maxBlur: number;
  layers: number;
  curve: number;
  fade: string;
};

/** Tint of a blurred bar: the app background at 85%, fading out with the blur. */
export const BAR_TINT = "color-mix(in oklab, var(--color-background) 85%, transparent)";

/**
 * Scrim behind text on artwork (content cards): the app background at 45%, so it dims the art in
 * the dark theme and lightens it in a light one, fading out with the blur.
 */
export const CARD_SCRIM = "color-mix(in oklab, color-mix(in oklab, var(--color-background) 73%, var(--card-accent, var(--color-background))) 75%, transparent)";

/**
 * Blur layers for in-card scrims. Grids show dozens of cards, each paying one backdrop blur per
 * layer, so cards use 5 (radii 0.64, 2.56, 5.76, 10.24, 16 px) instead of the bar's 8.
 */
export const CARD_BLUR_LAYERS = 5;

export interface BlurLayer {
  /** Blur radius in px. */
  radius: number;
  /** CSS mask for this layer (a linear-gradient along the fade direction). */
  mask: string;
}

/** Position `f` (0 = start of the fade, 1 = weak edge) as a gradient stop. */
function stop(f: number, fade: string): string {
  if (fade === "100%") return `${+(f * 100).toFixed(3)}%`;
  return `calc(100% - ${fade} * ${+(1 - f).toFixed(4)})`;
}

/**
 * Layers for a blur whose radius thins out along the fade instead of a single blur crossfading
 * to nothing.
 *
 * Layer k (radius growing with k) is opaque from the strong edge up to where it is the "pure"
 * radius, then ramps to transparent over one step. Drawn weakest first, at any point exactly two
 * neighbouring radii are visible, so the result interpolates between them: the blur radius
 * itself tapers. The last step crossfades the weakest radius with the unblurred backdrop.
 *
 * Radii follow `max * ((k + 1) / n) ^ curve`; `curve` > 1 keeps the blur strong longer and spends
 * more of the fade on fine radii, which is where the eye notices steps.
 */
export function progressiveBlurLayers({
  layers = EDGE_BLUR.layers,
  maxBlur = EDGE_BLUR.maxBlur,
  curve = EDGE_BLUR.curve,
  direction = EDGE_BLUR.direction,
  fade = EDGE_BLUR.fade,
}: {
  layers?: number;
  maxBlur?: number;
  curve?: number;
  direction?: BlurFadeDirection;
  fade?: string;
} = {}): BlurLayer[] {
  const n = Math.max(1, Math.round(layers));
  const dir = GRADIENT_DIR[direction];
  return Array.from({ length: n }, (_, k) => {
    const radius = maxBlur * ((k + 1) / n) ** curve;
    // Pure (fully opaque) until `pure`, transparent from `pure + 1/n` on.
    const pure = 1 - (k + 1) / n;
    const gone = pure + 1 / n;
    const mask = `linear-gradient(${dir}, black ${stop(pure, fade)}, transparent ${stop(gone, fade)})`;
    return { radius: +radius.toFixed(3), mask };
  });
}

/**
 * Eased alpha stops for the tint, so it fades without a visible band where it ends
 * (smoothstep-like: 1 → 0).
 */
function tintGradient(color: string, direction: BlurFadeDirection, fade: string): string {
  const steps = [0, 0.15, 0.3, 0.45, 0.6, 0.75, 0.9, 1];
  const stops = steps.map((f) => {
    const a = 1 - f * f * (3 - 2 * f);
    return `color-mix(in oklab, ${color} ${+(a * 100).toFixed(1)}%, transparent) ${stop(f, fade)}`;
  });
  return `linear-gradient(${GRADIENT_DIR[direction]}, ${stops.join(", ")})`;
}

export interface ProgressiveBlurProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Side the blur fades out towards. "down" = strong at the top, gone at the bottom. */
  direction?: BlurFadeDirection;
  /** Blur radius at the strong edge, px. */
  maxBlur?: number;
  /** Number of blur layers; more is smoother and costs more. 6–10 is plenty. */
  layers?: number;
  /** Radius curve exponent (see `progressiveBlurLayers`). */
  curve?: number;
  /**
   * Length of the fading part, measured from the weak edge (any CSS length). Before it the blur
   * stays at `maxBlur`. Default 3rem; "100%" makes the whole element the fade.
   */
  fade?: string;
  /** Optional color laid over the blur that fades out with it (e.g. a translucent background). */
  tint?: string;
}

/**
 * A blur that tapers: the radius thins out towards one edge, like the bars in Apple's apps.
 *
 * It blurs what is behind it (backdrop-filter), so place it as a background layer, e.g.
 * `absolute inset-0 -z-10` inside a positioned container, and let it overhang the container's
 * edge where the fade should happen. Don't put it inside an element that itself has
 * backdrop-filter, filter, opacity < 1 or a mask: those isolate the backdrop and the blur would
 * see nothing.
 */
export function ProgressiveBlur({
  direction = EDGE_BLUR.direction,
  maxBlur = EDGE_BLUR.maxBlur,
  layers = EDGE_BLUR.layers,
  curve = EDGE_BLUR.curve,
  fade = EDGE_BLUR.fade,
  tint,
  className,
  style,
  ...props
}: ProgressiveBlurProps) {
  const stack = React.useMemo(
    () => progressiveBlurLayers({ layers, maxBlur, curve, direction, fade }),
    [layers, maxBlur, curve, direction, fade],
  );
  return (
    <div aria-hidden className={cn("pointer-events-none relative", className)} style={style} {...props}>
      {stack.map((l, i) => (
        <div
          key={i}
          data-blur-layer={i === 0 ? "weak" : i === stack.length - 1 ? "strong" : "middle"}
          className="absolute inset-0"
          style={{
            backdropFilter: `blur(${l.radius}px)`,
            WebkitBackdropFilter: `blur(${l.radius}px)`,
            maskImage: l.mask,
            WebkitMaskImage: l.mask,
          }}
        />
      ))}
      {tint && <div className="absolute inset-0" style={{ backgroundImage: tintGradient(tint, direction, fade) }} />}
    </div>
  );
}

export interface BarBlurProps {
  /** Edge of the bar the blur tapers off past: "bottom" for a top bar, "top" for a bottom bar. */
  edge?: "bottom" | "top";
  /**
   * Whether the taper overhangs the bar. Pass `useScrolled()` for a top bar so content sitting just
   * below the bar at rest isn't blurred; at rest the taper stays inside the bar, over the page
   * background, where it's invisible.
   */
  overhang?: boolean;
  /**
   * `false`: full blur over the whole bar with no taper at all (one layer, `overhang` ignored). For a
   * bar with another blurred bar directly against its tapering edge, e.g. the phone tab bar under
   * the mini player, which carries the taper for both.
   */
  taper?: boolean;
  /** Defaults to {@link BAR_TINT}. */
  tint?: string;
  /**
   * How far the full blur continues past the bar's straight edge (a CSS length), over a bar
   * pinned beside it that draws no blur of its own: the mini player's blur runs on under the
   * phone tab bar, so the two read as one surface.
   */
  extend?: string;
  className?: string;
}

/**
 * The material of a blurred bar (header, bottom bar): full blur behind the bar, tapering off past
 * one edge with the locked {@link EDGE_BLUR} values. Put it first inside a positioned bar (sticky
 * or fixed) that has no background, blur, filter, opacity or mask of its own.
 */
export function BarBlur({ edge = "bottom", overhang = true, taper = true, tint = BAR_TINT, extend, className }: BarBlurProps) {
  const height = taper && overhang ? `calc(100% + ${EDGE_BLUR.fade})` : "100%";
  return (
    <ProgressiveBlur
      direction={edge === "bottom" ? "down" : "up"}
      tint={tint}
      {...(taper ? {} : { layers: 1, fade: "0px" })}
      className={cn(
        "absolute inset-x-0 -z-10 transition-[height] duration-300 ease-out",
        edge === "bottom" ? "top-0" : "bottom-0",
        className,
      )}
      style={
        extend
          ? { height: `calc(${height} + ${extend})`, [edge === "bottom" ? "top" : "bottom"]: `calc(-1 * ${extend})` }
          : { height }
      }
    />
  );
}
