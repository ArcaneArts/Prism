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
      if (e.key !== "Escape") return;
      // Handled: the detail page's own Escape (go back) must not fire as the dialog closes.
      e.preventDefault();
      cb.current();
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

/**
 * How far the on-screen keyboard (or anything else that shrinks the visual viewport) covers the
 * bottom of the layout viewport, in px, while `active`. 0 when the web view already resizes for
 * the keyboard or there is none.
 */
export function useKeyboardInset(active: boolean): number {
  const [inset, setInset] = React.useState(0);
  React.useEffect(() => {
    const vv = typeof window !== "undefined" ? window.visualViewport : null;
    if (!active || !vv) return;
    const update = () => setInset(Math.max(0, Math.round(window.innerHeight - vv.height - vv.offsetTop)));
    update();
    vv.addEventListener("resize", update);
    vv.addEventListener("scroll", update);
    return () => {
      vv.removeEventListener("resize", update);
      vv.removeEventListener("scroll", update);
      setInset(0);
    };
  }, [active]);
  return inset;
}

/**
 * Drag-down-to-close for a bottom flyout on touch screens. The drag starts only once `scroller` is
 * at its top (a downward drag scrolls the content back first) and not on a text field. Released
 * far enough or fast enough, the panel slides out and `onClose` runs; otherwise it springs back.
 * Only applies while `enabled()` says the flyout layout is showing.
 */
export function useSwipeToClose(
  active: boolean,
  panelRef: React.RefObject<HTMLElement | null>,
  scrollerRef: React.RefObject<HTMLElement | null>,
  enabled: () => boolean,
  onClose: () => void,
) {
  const close = useLatest(onClose);
  const isEnabled = useLatest(enabled);
  React.useEffect(() => {
    const panel = panelRef.current;
    if (!active || !panel) return;
    let tracking = false;
    let dragging = false;
    let startX = 0;
    let startY = 0;
    let dy = 0;
    let lastY = 0;
    let lastT = 0;
    let velocity = 0;
    const settle = (to: string, done?: () => void) => {
      panel.style.transition = "transform 260ms cubic-bezier(0.16, 1, 0.3, 1)";
      panel.style.transform = to;
      if (done) window.setTimeout(done, 200);
    };
    const onStart = (e: TouchEvent) => {
      if (!isEnabled.current() || e.touches.length !== 1) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable], [data-no-swipe]")) return;
      const scroller = scrollerRef.current;
      if (scroller && target && scroller.contains(target) && scroller.scrollTop > 0) return;
      const t = e.touches[0]!;
      tracking = true;
      dragging = false;
      startX = t.clientX;
      startY = t.clientY;
      lastY = t.clientY;
      lastT = e.timeStamp;
      dy = 0;
      velocity = 0;
    };
    const onMove = (e: TouchEvent) => {
      if (!tracking) return;
      const t = e.touches[0]!;
      const d = t.clientY - startY;
      if (!dragging) {
        const dx = Math.abs(t.clientX - startX);
        // Sideways or upward: a scroll or a slider, not a dismiss.
        if (dx > Math.abs(d) || d < -4) {
          tracking = false;
          return;
        }
        if (d < 6) return;
        const scroller = scrollerRef.current;
        if (scroller && scroller.scrollTop > 0) {
          tracking = false;
          return;
        }
        dragging = true;
        // The entrance animation would otherwise keep owning `transform`.
        panel.style.animation = "none";
        panel.style.transition = "none";
      }
      e.preventDefault();
      dy = Math.max(0, d);
      const dt = Math.max(1, e.timeStamp - lastT);
      velocity = (t.clientY - lastY) / dt;
      lastY = t.clientY;
      lastT = e.timeStamp;
      panel.style.transform = `translateY(${dy}px)`;
    };
    const onEnd = () => {
      if (!tracking) return;
      tracking = false;
      if (!dragging) return;
      dragging = false;
      if (dy > Math.min(140, panel.offsetHeight * 0.3) || velocity > 0.5) {
        settle(`translateY(${panel.offsetHeight + 24}px)`, () => close.current());
      } else {
        settle("translateY(0)");
      }
    };
    panel.addEventListener("touchstart", onStart, { passive: true });
    panel.addEventListener("touchmove", onMove, { passive: false });
    panel.addEventListener("touchend", onEnd);
    panel.addEventListener("touchcancel", onEnd);
    return () => {
      panel.removeEventListener("touchstart", onStart);
      panel.removeEventListener("touchmove", onMove);
      panel.removeEventListener("touchend", onEnd);
      panel.removeEventListener("touchcancel", onEnd);
    };
  }, [active, panelRef, scrollerRef, close, isEnabled]);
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

/**
 * How many of `total` items to render: `first` straight away, then `step` more each frame (as a
 * transition React may interrupt), so a long list never blocks the frame it appears in. Later
 * batches mount offscreen or below the fold and fade up as they arrive (`.prism-stagger`).
 */
export function useProgressiveCount(total: number, first: number, step = first): number {
  // Counted past `first`, so items that arrive later (data loading in) still show `first` at once.
  const [extra, setExtra] = React.useState(0);
  const count = Math.min(total, first + extra);
  React.useEffect(() => {
    if (count >= total) return;
    const frame = requestAnimationFrame(() => React.startTransition(() => setExtra((e) => e + step)));
    return () => cancelAnimationFrame(frame);
  }, [count, total, step]);
  return count;
}

/** Renders `children` (an array or fragment of siblings) a batch per frame; see {@link useProgressiveCount}. */
export function Progressive({ children, first, step }: { children: React.ReactNode; first: number; step?: number }) {
  const items = React.Children.toArray(children);
  const count = useProgressiveCount(items.length, first, step);
  return React.createElement(React.Fragment, null, items.slice(0, count));
}
