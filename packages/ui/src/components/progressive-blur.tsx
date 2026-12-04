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
  layers = 8,
  maxBlur = 16,
  curve = 2,
  direction = "down",
  fade = "100%",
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
   * stays at `maxBlur`. Default "100%": the whole element is the fade.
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
  direction = "down",
  maxBlur = 16,
  layers = 8,
  curve = 2,
  fade = "100%",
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
