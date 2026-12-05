import { useCallback, useState } from "react";
import { useRestrictions } from "./queries";
import { useAuthStore } from "./store";

/** Who is looking: the account, and the profile within it ("main" for the account's own). */
export function useViewerKey(): string | null {
  const userId = useAuthStore((s) => s.user?.id);
  const r = useRestrictions();
  if (!userId || !r.isSuccess) return null;
  return `${userId}:${r.data.profile_id ?? "main"}`;
}

function read<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? { ...fallback, ...JSON.parse(raw) } : fallback;
  } catch {
    return fallback;
  }
}

/**
 * A small preference remembered per viewer on this device (a sort, a filter). Storage may be
 * missing or full; the value still works for the session.
 */
export function useViewerPref<T extends object>(name: string, initial: T): [T, (next: T) => void] {
  const viewer = useViewerKey();
  const key = viewer ? `prism.pref.${name}.${viewer}` : null;
  const [state, setState] = useState<{ key: string | null; value: T }>(() => ({ key, value: key ? read(key, initial) : initial }));
  // A different viewer (or the viewer arriving) reads their own.
  const value = state.key === key ? state.value : key ? read(key, initial) : initial;
  if (state.key !== key) setState({ key, value });
  const set = useCallback(
    (next: T) => {
      setState({ key, value: next });
      if (!key) return;
      try {
        localStorage.setItem(key, JSON.stringify(next));
      } catch {
        // Private mode or a full disk: remembered until reload.
      }
    },
    [key],
  );
  return [value, set];
}
