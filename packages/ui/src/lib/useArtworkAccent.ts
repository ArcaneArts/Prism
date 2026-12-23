import { useEffect, useState } from "react";
import { useArtworkSource } from "../components/artwork";
interface Accent { color: string; on: string }

const cache = new Map<string, Accent | null>();

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [h / 6, s, l];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) {
    const v = Math.round(l * 255);
    return [v, v, v];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const hue2rgb = (t: number) => {
    let tt = t;
    if (tt < 0) tt += 1;
    if (tt > 1) tt -= 1;
    if (tt < 1 / 6) return p + (q - p) * 6 * tt;
    if (tt < 1 / 2) return q;
    if (tt < 2 / 3) return p + (q - p) * (2 / 3 - tt) * 6;
    return p;
  };
  return [
    Math.round(hue2rgb(h + 1 / 3) * 255),
    Math.round(hue2rgb(h) * 255),
    Math.round(hue2rgb(h - 1 / 3) * 255),
  ];
}

function relativeLuminance(r: number, g: number, b: number): number {
  const lin = (c: number) => {
    const v = c / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

function toHex(r: number, g: number, b: number): string {
  return `#${((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1)}`;
}

/**
 * Picks a vibrant, dark-surface-friendly accent color (and readable foreground) from an RGBA pixel
 * buffer. Returns `null` when the image has no meaningful chromatic pixels (pure black/white/gray).
 */
export function extractAccentFromPixels(rgba: Uint8ClampedArray): Accent | null {
  const BINS = 24;
  const weights = new Float64Array(BINS);
  const sumR = new Float64Array(BINS);
  const sumG = new Float64Array(BINS);
  const sumB = new Float64Array(BINS);

  for (let i = 0; i + 3 < rgba.length; i += 4) {
    const a = rgba[i + 3]!;
    if (a < 128) continue;
    const r = rgba[i]!;
    const g = rgba[i + 1]!;
    const b = rgba[i + 2]!;
    const [h, s, l] = rgbToHsl(r, g, b);
    if (s < 0.16 || l < 0.08 || l > 0.94) continue;
    const bin = Math.min(BINS - 1, Math.floor(h * BINS));
    // Prefer vivid mid-tones over dark muddy or washed-out pixels.
    const midTone = 1 - Math.abs(l - 0.52) * 1.4;
    const w = s * s * Math.max(0.15, midTone);
    weights[bin] = weights[bin]! + w;
    sumR[bin] = sumR[bin]! + r * w;
    sumG[bin] = sumG[bin]! + g * w;
    sumB[bin] = sumB[bin]! + b * w;
  }

  let bestBin = -1;
  let bestWeight = 0;
  for (let b = 0; b < BINS; b++) {
    if (weights[b]! > bestWeight) {
      bestWeight = weights[b]!;
      bestBin = b;
    }
  }
  if (bestBin < 0 || bestWeight <= 0) return null;

  const avgR = sumR[bestBin]! / bestWeight;
  const avgG = sumG[bestBin]! / bestWeight;
  const avgB = sumB[bestBin]! / bestWeight;
  const [h, s, l] = rgbToHsl(avgR, avgG, avgB);

  // Normalize lightness and saturation so the accent reads crisply on dark glass without neon glare.
  const tunedS = Math.min(0.86, Math.max(0.52, s));
  const tunedL = Math.min(0.64, Math.max(0.48, l));
  const [r, g, b] = hslToRgb(h, tunedS, tunedL);
  const on = relativeLuminance(r, g, b) > 0.34 ? "#09090b" : "#ffffff";
  return { color: toHex(r, g, b), on };
}

/**
 * An accent from a chosen `#rrggbb` color (a library's or a user's), toned like artwork accents
 * so it reads on dark glass; null when `hex` isn't a color.
 */
export function accentFromHex(hex: string | null | undefined): Accent | null {
  const m = hex?.trim().match(/^#?([0-9a-f]{6})$/i);
  if (!m) return null;
  const n = parseInt(m[1]!, 16);
  const [h, s, l] = rgbToHsl((n >> 16) & 255, (n >> 8) & 255, n & 255);
  const [r, g, b] = hslToRgb(h, s < 0.08 ? s : Math.min(0.9, Math.max(0.45, s)), Math.min(0.66, Math.max(0.42, l)));
  const on = relativeLuminance(r, g, b) > 0.34 ? "#09090b" : "#ffffff";
  return { color: toHex(r, g, b), on };
}

export function useArtworkAccent(coverUrl: string | null): Accent | null {
  const [, refresh] = useState(0);
  const source = useArtworkSource(coverUrl);

  useEffect(() => {
    if (!coverUrl || !source || cache.has(coverUrl)) return;

    let cancelled = false;
    const finish = (accent: Accent | null) => {
      if (cancelled) return;
      cache.set(coverUrl, accent);
      refresh(version => version + 1);
    };
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      if (cancelled) return;
      try {
        const size = 32;
        const canvas = document.createElement("canvas");
        canvas.width = size;
        canvas.height = size;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) {
          finish(null);
          return;
        }
        ctx.drawImage(img, 0, 0, size, size);
        const data = ctx.getImageData(0, 0, size, size).data;
        finish(extractAccentFromPixels(data));
      } catch {
        finish(null);
      }
    };
    img.onerror = () => {
      finish(null);
    };
    img.src = source;
    return () => {
      cancelled = true;
    };
  }, [coverUrl, source]);

  return coverUrl ? cache.get(coverUrl) ?? null : null;
}
