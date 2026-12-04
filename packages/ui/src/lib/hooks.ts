import * as React from "react";

/** Keeps the latest value in a ref, so effects can call it without re-running. */
export function useLatest<T>(value: T) {
  const ref = React.useRef(value);
  ref.current = value;
  return ref;
}

/** Calls `onEscape` on Escape while `active`. */
export function useEscape(active: boolean, onEscape: () => void) {
  const cb = useLatest(onEscape);
  React.useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") cb.current();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [active, cb]);
}

/** Calls `onOutside` when a pointer goes down outside every element in `refs` while `active`. */
export function useOutsidePointer(active: boolean, refs: React.RefObject<HTMLElement | null>[], onOutside: () => void) {
  const cb = useLatest(onOutside);
  React.useEffect(() => {
    if (!active) return;
    const onPointer = (e: PointerEvent) => {
      const target = e.target as Node;
      if (refs.every((r) => !r.current?.contains(target))) cb.current();
    };
    document.addEventListener("pointerdown", onPointer);
    return () => document.removeEventListener("pointerdown", onPointer);
    // refs are stable ref objects
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, cb]);
}

let scrollLocks = 0;
/** Stops the page behind an overlay from scrolling while `active` (nested overlays stack). */
export function useScrollLock(active: boolean) {
  React.useEffect(() => {
    if (!active) return;
    scrollLocks += 1;
    const prev = document.documentElement.style.overflow;
    document.documentElement.style.overflow = "hidden";
    return () => {
      scrollLocks -= 1;
      if (scrollLocks === 0) document.documentElement.style.overflow = prev;
    };
  }, [active]);
}

/** True when the user asked the OS for less motion. */
export function useReducedMotion(): boolean {
  const query = "(prefers-reduced-motion: reduce)";
  const [reduced, setReduced] = React.useState(
    () => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia(query).matches,
  );
  React.useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const mql = window.matchMedia(query);
    const onChange = () => setReduced(mql.matches);
    mql.addEventListener("change", onChange);
    return () => mql.removeEventListener("change", onChange);
  }, []);
  return reduced;
}

/**
 * True once the window has scrolled more than `threshold` px, e.g. to show a bar's scroll-edge
 * effect only while content is actually under the bar.
 */
export function useScrolled(threshold = 1): boolean {
  const [scrolled, setScrolled] = React.useState(() => typeof window !== "undefined" && window.scrollY > threshold);
  React.useEffect(() => {
    const onScroll = () => setScrolled(window.scrollY > threshold);
    onScroll();
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => window.removeEventListener("scroll", onScroll);
  }, [threshold]);
  return scrolled;
}

/**
 * True while page content continues more than `threshold` px past the bottom of the viewport, i.e.
 * something is under a bottom bar. The bottom-edge counterpart of {@link useScrolled}: a bottom
 * bar's taper overhangs only while this is true, so the last row stays sharp once scrolled to the end.
 * Re-measures on scroll, resize and when the page's content changes size.
 */
export function useContentBelow(threshold = 1): boolean {
  const [below, setBelow] = React.useState(false);
  React.useEffect(() => {
    const update = () => {
      const doc = document.documentElement;
      setBelow(doc.scrollHeight - (window.scrollY + window.innerHeight) > threshold);
    };
    update();
    window.addEventListener("scroll", update, { passive: true });
    window.addEventListener("resize", update);
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(update) : null;
    observer?.observe(document.body);
    return () => {
      window.removeEventListener("scroll", update);
      window.removeEventListener("resize", update);
      observer?.disconnect();
    };
  }, [threshold]);
  return below;
}
