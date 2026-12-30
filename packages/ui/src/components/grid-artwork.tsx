import * as React from "react";
import { extractAccentFromPixels } from "../lib/useArtworkAccent";
import { useArtworkSource } from "./artwork";

export interface GridArt {
  thumbnail?: string;
  /** Raw base64 JPEG included in the page response. */
  previewJpeg?: string;
  eager?: boolean;
}

// About two to three rows on a phone. Keep watching pending requests so a fling
// can abandon them, but leave a finished image mounted for the trip back.
const watchers = new Map<Element, (near: boolean) => void>();
let observer: IntersectionObserver | undefined;
function watch(frame: Element, update: (near: boolean) => void) {
  observer ??= new IntersectionObserver(entries => {
    for (const entry of entries) watchers.get(entry.target)?.(entry.isIntersecting);
  }, { rootMargin: "480px 0px" });
  watchers.set(frame, update);
  observer.observe(frame);
  return () => {
    watchers.delete(frame);
    observer?.unobserve(frame);
    if (!watchers.size) {
      observer?.disconnect();
      observer = undefined;
    }
  };
}

// The browser can paint normally even if these optional decode hints fail or
// all slots are busy. Never queue a backlog of images during a fast scroll.
let decoding = 0;
function warm(image: HTMLImageElement) {
  if (!image.decode || decoding >= 3) return;
  decoding++;
  void image.decode().catch(() => {}).finally(() => decoding--);
}

function posterUrl(original: string, thumbnail?: string) {
  if (!thumbnail || typeof window === "undefined") return original;
  return window.innerWidth < 768 || window.matchMedia?.("(pointer: coarse)").matches ? thumbnail : original;
}

// Sample the inline JPEG (also readable for cross-origin servers), or the
// displayed image on older servers. Never request another poster for its tint.
function accentFromImage(image: HTMLImageElement) {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 16;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) return null;
    context.drawImage(image, 0, 0, 16, 16);
    return extractAccentFromPixels(context.getImageData(0, 0, 16, 16).data);
  } catch {
    // An original served cross-origin without CORS can still be displayed.
    return null;
  }
}

interface GridArtworkProps extends GridArt {
  original: string;
  onError: (url: string) => void;
  onAccent: (accent: NonNullable<ReturnType<typeof accentFromImage>>) => void;
}

export function GridArtwork({ original, thumbnail, previewJpeg, eager, onError, onAccent }: GridArtworkProps) {
  const frame = React.useRef<HTMLDivElement>(null);
  const preview = React.useRef<HTMLImageElement>(null);
  const image = React.useRef<HTMLImageElement>(null);
  const [near, setNear] = React.useState(false);
  const [ready, setReady] = React.useState<string>();
  const nativeLazy = !eager && typeof IntersectionObserver === "undefined";
  const active = eager || near || !!ready || nativeLazy;
  const request = active ? posterUrl(original, thumbnail) : null;
  const source = useArtworkSource(request);

  React.useEffect(() => {
    if (!eager && !ready && !nativeLazy && frame.current) return watch(frame.current, setNear);
  }, [eager, ready, nativeLazy]);

  React.useEffect(() => {
    if (request && source === null) onError(request);
  }, [request, source, onError]);

  const started = React.useRef(0);
  React.useLayoutEffect(() => {
    if (request) started.current = performance.now();
  }, [request]);
  React.useLayoutEffect(() => {
    const img = image.current;
    if (!img) return;
    if (img.complete && img.naturalWidth) started.current = Infinity;
    else if (!nativeLazy) warm(img);
  }, [source, nativeLazy]);

  function loaded(img: HTMLImageElement) {
    if (!source || ready === source) return;
    const tiny = preview.current;
    const availablePreview = tiny?.complete && tiny.naturalWidth ? tiny : null;
    const cold = performance.now() - started.current > 50;
    const accent = accentFromImage(availablePreview ?? img);
    if (accent) onAccent(accent);
    // Keep the sharp layer paintable from the outset. Only animate if a
    // preview was actually visible long enough to warrant a transition.
    if (availablePreview && cold && img.animate &&
        !window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      const fade = img.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 110, easing: "ease-out" });
      fade.onfinish = fade.oncancel = () => {
        if (image.current === img) setReady(source);
      };
    } else {
      setReady(source);
    }
  }

  return (
    <div ref={frame} className="relative h-full w-full">
      {previewJpeg && (!source || ready !== source) && (
        <img ref={preview} alt="" src={`data:image/jpeg;base64,${previewJpeg}`} loading={active ? "eager" : "lazy"}
          className="absolute inset-0 h-full w-full scale-125 object-cover blur-[3px]" />
      )}
      {source && request && (
        <img key={source} ref={image} src={source} alt="" loading={nativeLazy ? "lazy" : "eager"}
          fetchPriority={eager ? "high" : "auto"} decoding="async"
          onLoad={event => loaded(event.currentTarget)} onError={() => onError(request)}
          className="relative h-full w-full object-cover transition duration-500 group-hover:scale-105" />
      )}
    </div>
  );
}
