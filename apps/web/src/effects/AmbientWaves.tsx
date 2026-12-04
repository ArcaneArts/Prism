import { Component, Suspense, lazy, useMemo, type ReactNode } from "react";
import { cn } from "@prism/ui";
import { buildAccentPalette, useEffects } from "./EffectsContext";

const LazySilkWaves = lazy(() => import("../components/react-bits/silk-waves"));

class WebGlBoundary extends Component<{ fallback: ReactNode; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}

function StaticAccentGlow({ className }: { className?: string }) {
  return (
    <div
      aria-hidden="true"
      className={cn("pointer-events-none absolute inset-0", className)}
      style={{
        background:
          "radial-gradient(ellipse 80% 70% at 25% 20%, color-mix(in srgb, var(--accent) 26%, transparent), transparent 70%), radial-gradient(ellipse 65% 60% at 85% 85%, color-mix(in srgb, var(--accent) 18%, transparent), transparent 72%)",
      }}
    />
  );
}

export interface AmbientWavesProps {
  /** Override the current section accent color (e.g. on the signed-out Auth screen). */
  accentHex?: string;
  opacity?: number;
  speed?: number;
  scale?: number;
  /** Pattern rotation in degrees; a tall phone screen reads better turned 90°. */
  rotation?: number;
  className?: string;
}

/**
 * Accent-tinted flowing silk wave backdrop powered by React Bits `SilkWaves`.
 * Lazy-loads Three.js in its own async chunk, pauses/unmounts automatically while any player
 * or reader is open or under `prefers-reduced-motion`, and falls back to a static CSS glow if
 * WebGL is unavailable.
 */
export function AmbientWaves({
  accentHex,
  opacity = 0.35,
  speed = 0.45,
  scale = 1.8,
  rotation = 0,
  className,
}: AmbientWavesProps) {
  const { paused, accentHex: ctxAccent } = useEffects();
  const hex = accentHex ?? ctxAccent;
  const colors = useMemo(() => buildAccentPalette(hex), [hex]);

  if (paused) {
    return <StaticAccentGlow className={className} />;
  }

  return (
    <div
      aria-hidden="true"
      className={cn("pointer-events-none absolute inset-0 overflow-hidden", className)}
      data-testid="ambient-waves"
    >
      <WebGlBoundary fallback={<StaticAccentGlow />}>
        <Suspense fallback={<StaticAccentGlow />}>
          <LazySilkWaves
            colors={colors}
            speed={speed}
            scale={scale}
            rotation={rotation}
            opacity={opacity}
            brightness={0.9}
            complexity={0.85}
            className="h-full w-full"
          />
        </Suspense>
      </WebGlBoundary>
    </div>
  );
}
