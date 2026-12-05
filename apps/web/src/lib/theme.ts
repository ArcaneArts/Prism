import { useSyncExternalStore } from "react";

/**
 * Light, Dark, or System (the default, following the device live). Kept per device in
 * localStorage, and applied as `data-theme` on <html>; index.css keys the light palette off it.
 * index.html applies the same choice before the first paint, so nothing flashes.
 */
export type ThemePref = "system" | "light" | "dark";

const KEY = "prism.theme";
const query = typeof window !== "undefined" ? window.matchMedia?.("(prefers-color-scheme: light)") : undefined;
const listeners = new Set<() => void>();

function read(): ThemePref {
  try {
    const v = localStorage.getItem(KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

let pref: ThemePref = read();

function resolved(p: ThemePref): "light" | "dark" {
  if (p !== "system") return p;
  return query?.matches ? "light" : "dark";
}

function apply() {
  document.documentElement.dataset.theme = resolved(pref);
  listeners.forEach((l) => l());
}

/** Applies the saved choice and follows the device while it's on System. Call once at startup. */
export function initTheme() {
  apply();
  query?.addEventListener("change", () => {
    if (pref === "system") apply();
  });
}

export function setThemePref(next: ThemePref) {
  pref = next;
  try {
    if (next === "system") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, next);
  } catch {
    // Private windows can refuse storage; the choice still holds until reload.
  }
  apply();
}

function subscribe(l: () => void) {
  listeners.add(l);
  return () => listeners.delete(l);
}

/** The viewer's choice. */
export function useThemePref(): ThemePref {
  return useSyncExternalStore(subscribe, () => pref);
}

/** The theme showing now, after resolving System. */
export function useTheme(): "light" | "dark" {
  return useSyncExternalStore(subscribe, () => resolved(pref));
}
