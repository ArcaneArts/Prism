import * as React from "react";
import { cn } from "../lib/utils";

/** Shortest thumb, so a very long page still has something to grab. */
const MIN_THUMB = 32;
/** Marks the page whose native scrollbar this replaces (styles.css hides it). */
const ROOT_CLASS = "prism-page-scrollbar";
const FINE_POINTER = "(pointer: fine)";

function usePointerFine(): boolean {
  return React.useSyncExternalStore(
    (onChange) => {
      if (typeof window.matchMedia !== "function") return () => {};
      const mq = window.matchMedia(FINE_POINTER);
      mq.addEventListener("change", onChange);
      return () => mq.removeEventListener("change", onChange);
    },
    () => typeof window.matchMedia === "function" && window.matchMedia(FINE_POINTER).matches,
    () => false,
  );
}

/**
 * The page's scrollbar, floating over the content instead of reserving a gutter beside it, so
 * the page (a detail page's art and color included) runs to the window's right edge. Same look
 * as every other scrollbar (styles.css): a thin rounded thumb, no track. Scrolling itself stays
 * native (wheel, trackpad, keyboard); this only draws the thumb and lets it be dragged, or
 * clicked beside to jump there.
 *
 * Mouse and trackpad only: touch devices keep their native overlay indicators. `bottom` keeps
 * the thumb clear of bars pinned to the bottom of the window (a CSS length).
 *
 * Above the header (z-30), under the mini player (z-40, which expands over it) and overlays.
 */
export function PageScrollbar({ bottom = "0px" }: { bottom?: string }) {
  const fine = usePointerFine();
  const trackRef = React.useRef<HTMLDivElement>(null);
  const thumbRef = React.useRef<HTMLDivElement>(null);
  const [scrollable, setScrollable] = React.useState(false);
  const [dragging, setDragging] = React.useState(false);
  const drag = React.useRef<{ startY: number; startScroll: number; perPx: number } | null>(null);
  const geometry = React.useRef({ track: 0, thumb: 0, max: 0 });

  React.useEffect(() => {
    if (!fine) return;
    const root = document.documentElement;
    root.classList.add(ROOT_CLASS);
    let frame = 0;
    const update = () => {
      frame = 0;
      const track = trackRef.current;
      const thumb = thumbRef.current;
      if (!track || !thumb) return;
      const view = window.innerHeight;
      const total = root.scrollHeight;
      const max = total - view;
      // An overlay that locks the page (useScrollLock) hides the thumb with it.
      const can = max > 1 && getComputedStyle(root).overflowY !== "hidden";
      setScrollable(can);
      if (!can) return;
      const trackH = track.clientHeight;
      const size = Math.min(trackH, Math.max(MIN_THUMB, (trackH * view) / total));
      const pos = (trackH - size) * Math.min(1, Math.max(0, window.scrollY / max));
      geometry.current = { track: trackH, thumb: size, max };
      thumb.style.height = `${size}px`;
      thumb.style.transform = `translateY(${pos}px)`;
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    schedule();
    window.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    const resize = new ResizeObserver(schedule);
    resize.observe(document.body);
    if (trackRef.current) resize.observe(trackRef.current);
    const locks = new MutationObserver(schedule);
    locks.observe(root, { attributes: true, attributeFilter: ["style", "class"] });
    return () => {
      if (frame) cancelAnimationFrame(frame);
      window.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      resize.disconnect();
      locks.disconnect();
      root.classList.remove(ROOT_CLASS);
    };
  }, [fine]);

  if (!fine) return null;

  const onThumbDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const { track, thumb, max } = geometry.current;
    const room = track - thumb;
    drag.current = { startY: e.clientY, startScroll: window.scrollY, perPx: room > 0 ? max / room : 0 };
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
  };
  const onThumbMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    window.scrollTo({ top: d.startScroll + (e.clientY - d.startY) * d.perPx, behavior: "instant" });
  };
  const onThumbUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    drag.current = null;
    e.currentTarget.releasePointerCapture(e.pointerId);
    setDragging(false);
  };
  // A click beside the thumb jumps there: the thumb centers on the click.
  const onTrackDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !trackRef.current) return;
    e.preventDefault();
    const { track, thumb, max } = geometry.current;
    const room = track - thumb;
    if (room <= 0) return;
    const y = e.clientY - trackRef.current.getBoundingClientRect().top - thumb / 2;
    window.scrollTo({ top: (Math.min(room, Math.max(0, y)) / room) * max, behavior: "instant" });
  };

  return (
    <div
      ref={trackRef}
      aria-hidden
      data-testid="page-scrollbar"
      onPointerDown={onTrackDown}
      className={cn("fixed right-0 top-0 z-[35] w-3 select-none", !scrollable && "pointer-events-none invisible")}
      style={{ bottom }}
    >
      <div
        ref={thumbRef}
        onPointerDown={onThumbDown}
        onPointerMove={onThumbMove}
        onPointerUp={onThumbUp}
        onPointerCancel={onThumbUp}
        className="group absolute inset-x-0 top-0 will-change-transform"
      >
        <span
          className={cn(
            "absolute inset-y-0.5 right-0.5 w-[5px] rounded-full bg-[var(--scrollbar-thumb)] transition-colors duration-150 group-hover:bg-[var(--scrollbar-thumb-hover)]",
            dragging && "bg-[var(--scrollbar-thumb-active)] group-hover:bg-[var(--scrollbar-thumb-active)]",
          )}
        />
      </div>
    </div>
  );
}
