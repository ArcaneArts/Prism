import { useCallback, useEffect, useRef } from "react";

/**
 * Crossfades `--accent` / `--accent-on` on an element a frame at a time.
 *
 * Not a CSS transition: both are registered `<color>` properties (index.css), and Chromium's
 * renderer crashed when the window resized while one of them was transitioning (a phone turning
 * as a detail page opens or a new song's color arrives).
 */
export interface AccentColors {
  color: string;
  on: string;
}

const FADE_MS = 450;
const fades = new WeakMap<HTMLElement, { frame: number; to: AccentColors }>();

/** CSS `ease`, near enough. */
function ease(k: number): number {
  return k < 0.5 ? 2 * k * k : 1 - (-2 * k + 2) ** 2 / 2;
}

/** Stops a running fade on `el`, leaving the colors where they had got to. */
export function stopAccentFade(el: HTMLElement) {
  const running = fades.get(el);
  if (running) cancelAnimationFrame(running.frame);
  fades.delete(el);
}

/**
 * Sets the element's accent. With `fade`, it crossfades from the color the element shows now
 * (its computed color, so an interrupted fade carries on from where it was), unless the user asks
 * for reduced motion. Setting the accent it already has, or is fading to, changes nothing.
 */
export function setAccentVars(el: HTMLElement, accent: AccentColors, fade: boolean) {
  const style = el.style;
  const heading = fades.get(el)?.to ?? { color: style.getPropertyValue("--accent"), on: style.getPropertyValue("--accent-on") };
  if (heading.color === accent.color && heading.on === accent.on) return;
  stopAccentFade(el);
  const computed = getComputedStyle(el);
  const from = { color: computed.getPropertyValue("--accent").trim(), on: computed.getPropertyValue("--accent-on").trim() };
  const snap = () => {
    style.setProperty("--accent", accent.color);
    style.setProperty("--accent-on", accent.on);
  };
  if (!fade || !from.color || !from.on || window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
    snap();
    return;
  }
  const start = performance.now();
  const step = (now: number) => {
    const k = Math.min(1, (now - start) / FADE_MS);
    if (k >= 1) {
      fades.delete(el);
      snap();
      return;
    }
    const left = Math.round((1 - ease(k)) * 1000) / 10;
    style.setProperty("--accent", `color-mix(in oklab, ${from.color} ${left}%, ${accent.color})`);
    style.setProperty("--accent-on", `color-mix(in oklab, ${from.on} ${left}%, ${accent.on})`);
    const running = fades.get(el);
    if (running) running.frame = requestAnimationFrame(step);
  };
  fades.set(el, { frame: requestAnimationFrame(step), to: { color: accent.color, on: accent.on } });
}

/**
 * A callback ref that gives the element `accent`: set at once when the element mounts, then
 * crossfaded whenever the accent changes.
 */
export function useAccentVars(accent: AccentColors) {
  const node = useRef<HTMLElement | null>(null);
  const latest = useRef(accent);
  latest.current = accent;
  const ref = useCallback((el: HTMLElement | null) => {
    if (node.current && node.current !== el) stopAccentFade(node.current);
    node.current = el;
    if (el) setAccentVars(el, latest.current, false);
  }, []);
  useEffect(() => {
    if (node.current) setAccentVars(node.current, accent, true);
  }, [accent.color, accent.on]);
  useEffect(() => () => {
    if (node.current) stopAccentFade(node.current);
  }, []);
  return ref;
}
