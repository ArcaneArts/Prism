import { createContext, useContext, useMemo, type ReactNode } from "react";
import { useReducedMotion } from "@prism/ui";

export interface EffectsState {
  /** True when ambient/animated effects should pause or unmount (player/reader open or reduced motion). */
  paused: boolean;
  /** True when the user prefers reduced motion. */
  reducedMotion: boolean;
  /** Current section accent color hex (e.g. `#8b5cf6`, `#e3242b`, `#1ed760`). */
  accentHex: string;
}

const DEFAULT_ACCENT = "#8b5cf6";

const EffectsContext = createContext<EffectsState>({
  paused: false,
  reducedMotion: false,
  accentHex: DEFAULT_ACCENT,
});

export function EffectsProvider({
  paused,
  accentHex,
  children,
}: {
  paused: boolean;
  accentHex?: string;
  children: ReactNode;
}) {
  const reducedMotion = useReducedMotion();
  const value = useMemo<EffectsState>(
    () => ({
      paused: paused || reducedMotion,
      reducedMotion,
      accentHex: accentHex ?? DEFAULT_ACCENT,
    }),
    [paused, reducedMotion, accentHex]
  );
  return <EffectsContext.Provider value={value}>{children}</EffectsContext.Provider>;
}

export function useEffects(): EffectsState {
  return useContext(EffectsContext);
}

function parseHex(hex: string): [number, number, number] {
  const clean = hex.replace("#", "").trim();
  if (clean.length === 3) {
    const r = parseInt(clean[0]! + clean[0]!, 16);
    const g = parseInt(clean[1]! + clean[1]!, 16);
    const b = parseInt(clean[2]! + clean[2]!, 16);
    return [r, g, b];
  }
  const n = parseInt(clean.slice(0, 6), 16);
  if (Number.isNaN(n)) return [139, 92, 246];
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function mixHex(a: [number, number, number], b: [number, number, number], t: number): string {
  const r = Math.round(a[0] + (b[0] - a[0]) * t);
  const g = Math.round(a[1] + (b[1] - a[1]) * t);
  const bl = Math.round(a[2] + (b[2] - a[2]) * t);
  return `#${((1 << 24) | (r << 16) | (g << 8) | bl).toString(16).slice(1)}`;
}

/** Builds an 8-stop dark-surface-to-accent palette for SilkWaves from any section accent hex. */
export function buildAccentPalette(accentHex: string): string[] {
  const base: [number, number, number] = [9, 9, 13];
  const accent = parseHex(accentHex);
  const lift: [number, number, number] = [
    Math.min(255, accent[0] + 45),
    Math.min(255, accent[1] + 45),
    Math.min(255, accent[2] + 45),
  ];
  return [
    mixHex(base, accent, 0.08),
    mixHex(base, accent, 0.16),
    mixHex(base, accent, 0.28),
    mixHex(base, accent, 0.42),
    mixHex(base, accent, 0.58),
    mixHex(base, accent, 0.76),
    mixHex(accent, lift, 0.25),
    mixHex(accent, lift, 0.55),
  ];
}
