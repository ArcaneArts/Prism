import { useSyncExternalStore } from "react";
import type { PlayerEngineKind } from "@prism/player";

const KEY = "prism.player.engine";
const listeners = new Set<() => void>();

function read(): PlayerEngineKind {
  try {
    const v = localStorage.getItem(KEY);
    return v === "mpv" ? "mpv" : "html5";
  } catch {
    return "html5";
  }
}

let current: PlayerEngineKind = read();

export function getPlayerEnginePref(): PlayerEngineKind {
  return current;
}

export function setPlayerEnginePref(next: PlayerEngineKind): void {
  current = next;
  try {
    if (next === "html5") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, next);
  } catch {
    // Ignore private-browsing storage errors.
  }
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function usePlayerEnginePref(): PlayerEngineKind {
  return useSyncExternalStore(subscribe, () => current);
}

export function isDesktopRuntime(): boolean {
  return typeof window !== "undefined" && window.__PRISM_PLATFORM__?.runtime === "desktop";
}
