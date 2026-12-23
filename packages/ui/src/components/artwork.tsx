import { createContext, useContext, useEffect, useRef, useState, type ComponentPropsWithoutRef, type RefObject } from "react";

interface ArtworkLoader {
  handles: (url: string) => boolean;
  acquire: (url: string, receive: (source: string | null) => void) => () => void;
}

export const ArtworkContext = createContext<ArtworkLoader | null>(null);

export function createArtworkLoader(
  handles: ArtworkLoader["handles"],
  load: (url: string, signal: AbortSignal) => Promise<Blob>,
): ArtworkLoader {
  const active = new Map<string, {
    controller: AbortController;
    source: Promise<string | null>;
    readers: number;
  }>();
  return {
    handles,
    acquire(url, receive) {
      let entry = active.get(url);
      if (!entry) {
        const controller = new AbortController();
        const source = load(url, controller.signal).then(blob => {
          controller.signal.throwIfAborted();
          return URL.createObjectURL(blob);
        }).catch(() => null);
        entry = { controller, source, readers: 0 };
        active.set(url, entry);
      }
      entry.readers++;
      let closed = false;
      void entry.source.then(source => {
        if (!closed) receive(source);
      });
      return () => {
        if (closed) return;
        closed = true;
        entry.readers--;
        if (entry.readers > 0) return;
        active.delete(url);
        entry.controller.abort();
        void entry.source.then(source => {
          if (source) URL.revokeObjectURL(source);
        });
      };
    },
  };
}

export function useArtworkSource(url: string | null, lazy?: RefObject<HTMLImageElement | null>) {
  const loader = useContext(ArtworkContext);
  const linked = url && loader?.handles(url) ? url : null;
  const [result, setResult] = useState<{ url: string; loader: ArtworkLoader; source: string | null }>();
  useEffect(() => {
    setResult(undefined);
    if (!loader || !linked) return;
    const start = () => loader.acquire(linked, source => setResult({ url: linked, loader, source }));
    if (!lazy?.current || typeof IntersectionObserver === "undefined") return start();
    let release: (() => void) | undefined;
    let closed = false;
    const observer = new IntersectionObserver(entries => {
      if (closed || release || !entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      release = start();
    }, { rootMargin: "400px" });
    observer.observe(lazy.current);
    return () => {
      closed = true;
      observer.disconnect();
      release?.();
    };
  }, [loader, linked, lazy]);
  if (!linked) return url;
  return result?.url === linked && result.loader === loader ? result.source : undefined;
}

type ArtworkImageProps = Omit<ComponentPropsWithoutRef<"img">, "src" | "onError"> & { src?: string; onError?: () => void };

export function ArtworkImage(props: ArtworkImageProps) {
  const loader = useContext(ArtworkContext);
  if (!props.src || !loader?.handles(props.src)) return <img {...props} />;
  return <LinkedImage key={props.src} {...props} />;
}

function LinkedImage({ src, onError, ...props }: ArtworkImageProps) {
  const image = useRef<HTMLImageElement>(null);
  const source = useArtworkSource(src ?? null, props.loading === "lazy" ? image : undefined);
  useEffect(() => {
    if (src && source === null) onError?.();
  }, [src, source, onError]);
  return <img {...props} ref={image} src={source ?? undefined} onError={onError} />;
}
