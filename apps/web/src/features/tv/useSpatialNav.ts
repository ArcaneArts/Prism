import { useEffect, useRef } from "react";
import { pickSpatialTarget, type SpatialDirection } from "./spatialNav";

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), input:not([disabled]), select:not([disabled]), a[href], [tabindex="0"]';

function isVisible(el: HTMLElement): boolean {
  if (el.closest("[inert], [hidden]")) return false;
  const style = window.getComputedStyle(el);
  if (style.display === "none" || style.visibility === "hidden") return false;
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
}

function listFocusables(root: ParentNode): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(isVisible);
}

const KEY_TO_DIR: Record<string, SpatialDirection | undefined> = {
  ArrowLeft: "left",
  ArrowRight: "right",
  ArrowUp: "up",
  ArrowDown: "down",
};

/**
 * Spatial D-pad navigation inside `scopeSelector`: arrow keys move geometric focus, Enter clicks
 * custom focusables, and Escape / Backspace / Android TV Back invoke `onBack`.
 */
export function useSpatialNav(opts: {
  enabled: boolean;
  scopeSelector: string;
  /** Changes when the scope holds something new (the next episode's player), to focus into it again. */
  scopeKey?: string;
  onBack?: () => boolean;
}) {
  const { enabled, scopeSelector, scopeKey, onBack } = opts;
  const onBackRef = useRef(onBack);
  onBackRef.current = onBack;

  useEffect(() => {
    if (!enabled) return;
    const ensureFocus = () => {
      const scope = document.querySelector(scopeSelector) ?? document.body;
      const active = document.activeElement as HTMLElement | null;
      if (active && scope.contains(active) && active !== document.body && isVisible(active)) return;
      const preferred = scope.querySelector<HTMLElement>("[data-tv-autofocus]");
      if (preferred && isVisible(preferred)) {
        preferred.focus({ preventScroll: false });
        return;
      }
      const first = listFocusables(scope)[0];
      first?.focus({ preventScroll: false });
    };
    const raf = window.requestAnimationFrame(ensureFocus);
    const timer = window.setTimeout(ensureFocus, 120);
    return () => {
      window.cancelAnimationFrame(raf);
      window.clearTimeout(timer);
    };
  }, [enabled, scopeSelector, scopeKey]);

  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      const target = e.target instanceof HTMLElement ? e.target : null;
      const inTextInput =
        target instanceof HTMLInputElement &&
        target.type !== "range" &&
        target.type !== "checkbox" &&
        target.type !== "button" &&
        target.type !== "submit";
      const inRange = (target instanceof HTMLInputElement && target.type === "range") ||
        target?.getAttribute("role") === "slider";

      if (e.key === "Escape" || e.key === "BrowserBack" || e.key === "GoBack" || (e.key === "Backspace" && !inTextInput)) {
        if (onBackRef.current?.()) {
          e.preventDefault();
          e.stopPropagation();
        }
        return;
      }

      const dir = KEY_TO_DIR[e.key];
      if (dir) {
        if ((inTextInput || inRange) && (dir === "left" || dir === "right")) return;
        const scope = document.querySelector(scopeSelector) ?? document.body;
        const all = listFocusables(scope);
        if (all.length === 0) return;
        const current = document.activeElement as HTMLElement | null;
        if (!current || !scope.contains(current) || !isVisible(current)) {
          e.preventDefault();
          e.stopPropagation();
          (scope.querySelector<HTMLElement>("[data-tv-autofocus]") ?? all[0])?.focus();
          return;
        }
        const others = all.filter((el) => el !== current);
        const idx = pickSpatialTarget(
          current.getBoundingClientRect(),
          others.map((el) => el.getBoundingClientRect()),
          dir,
        );
        if (idx >= 0) {
          // A focus move must not also adjust the control we just left.
          e.preventDefault();
          e.stopPropagation();
          const next = others[idx]!;
          next.focus({ preventScroll: true });
          next.scrollIntoView({ block: "nearest", inline: "nearest" });
        }
        return;
      }

      if (e.key === "Enter" && target && target.getAttribute("tabindex") === "0" && target.tagName !== "BUTTON") {
        e.preventDefault();
        target.click();
      }
    };

    // Let an open player panel consume Escape at window capture before leaving the page.
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [enabled, scopeSelector]);
}
