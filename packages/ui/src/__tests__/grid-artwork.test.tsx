import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ArtworkContext, createArtworkLoader } from "../components/artwork";
import { PosterCard } from "../components/media";

const gridArt = { thumbnail: "/small", previewJpeg: "dGlueQ==", eager: true };
const tiny = (root: Element) => root.querySelector<HTMLImageElement>('img[src^="data:"]');
const sharp = (root: Element) => root.querySelector<HTMLImageElement>('img:not([src^="data:"])');

function observeGrid() {
  const observe = vi.fn((_frame: Element) => {});
  const unobserve = vi.fn();
  let notify: IntersectionObserverCallback;
  const observer = vi.fn(function (callback: IntersectionObserverCallback) {
    notify = callback;
    return { observe, unobserve, disconnect: vi.fn() };
  });
  vi.stubGlobal("IntersectionObserver", observer);
  function intersect(isIntersecting: boolean, ...indices: number[]) {
    const entries = indices.map(i => ({ target: observe.mock.calls[i]![0], isIntersecting }));
    act(() => notify(entries as IntersectionObserverEntry[], {} as IntersectionObserver));
  }
  return { observer, observe, unobserve, intersect };
}

function loaded(image: HTMLImageElement) {
  Object.defineProperties(image, { complete: { value: true }, naturalWidth: { value: 16 } });
}

const decode = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "decode");

beforeEach(() => {
  vi.stubGlobal("innerWidth", 390);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  if (decode) Object.defineProperty(HTMLImageElement.prototype, "decode", decode);
  else Reflect.deleteProperty(HTMLImageElement.prototype, "decode");
});

describe("PosterCard grid artwork", () => {
  it("paints the tiny JPEG under the sharp image, then fades only the cold layer without waiting for decode", () => {
    const now = vi.spyOn(performance, "now").mockReturnValue(0);
    const decodeImage = vi.fn(() => Promise.reject(new Error("decode interrupted")));
    Object.defineProperty(HTMLImageElement.prototype, "decode", { configurable: true, value: decodeImage });
    const drawImage = vi.fn();
    vi.mocked(HTMLCanvasElement.prototype.getContext).mockReturnValue({
      drawImage, getImageData: () => ({ data: new Uint8ClampedArray([226, 45, 20, 255]) }),
    } as unknown as CanvasRenderingContext2D);
    const extraImage = vi.fn();
    vi.stubGlobal("Image", extraImage);
    const { container, getByRole } = render(<PosterCard title="Movie" art="/full" gridArt={gridArt} />);
    const preview = tiny(container)!;
    const poster = sharp(container)!;
    expect(preview.src).toBe("data:image/jpeg;base64,dGlueQ==");
    expect(preview.className).toMatch(/scale-125.*blur/);
    expect(poster.getAttribute("src")).toBe("/small");
    expect(poster.getAttribute("fetchpriority")).toBe("high");
    expect(poster.className).not.toContain("opacity-0");
    expect(decodeImage.mock.instances).toEqual([poster]);
    const card = getByRole("button", { name: "Movie" });
    expect([...card.querySelectorAll("div")].some(el => el.style.backdropFilter)).toBe(true);
    loaded(preview);
    const animation = { onfinish: () => {} };
    Object.assign(poster, { animate: vi.fn(() => animation) });
    now.mockReturnValue(100);
    fireEvent.load(poster);
    expect(poster.animate).toHaveBeenCalledWith([{ opacity: 0 }, { opacity: 1 }], expect.objectContaining({ duration: 110 }));
    expect(tiny(container)).toBe(preview);
    expect(drawImage.mock.calls[0]?.[0]).toBe(preview);
    expect((container.firstElementChild as HTMLElement).style.getPropertyValue("--card-accent")).toMatch(/^#/);
    expect(extraImage).not.toHaveBeenCalled();
    act(() => animation.onfinish());
    expect(tiny(container)).toBeNull();
    expect(sharp(container)).toBe(poster);
  });

  it.each(["complete", "fast", "reduced", "broken preview"])("skips the fade for %s loads", mode => {
    const now = vi.spyOn(performance, "now").mockReturnValue(0);
    vi.stubGlobal("matchMedia", () => ({ matches: mode === "reduced" }));
    if (mode === "complete") {
      vi.spyOn(HTMLImageElement.prototype, "complete", "get").mockReturnValue(true);
      vi.spyOn(HTMLImageElement.prototype, "naturalWidth", "get").mockReturnValue(360);
    }
    const { container } = render(<PosterCard title="Movie" art="/full" gridArt={gridArt} />);
    if (mode !== "broken preview") loaded(tiny(container)!);
    const poster = sharp(container)!;
    poster.animate = vi.fn();
    now.mockReturnValue(mode === "fast" ? 5 : 100);
    fireEvent.load(poster);
    expect(poster.animate).not.toHaveBeenCalled();
    expect(tiny(container)).toBeNull();
    expect(sharp(container)).toBe(poster);
  });

  it("keeps the preview through thumbnail failure, resets on replacement and falls back to the generated cover", () => {
    const { container, rerender } = render(<PosterCard title="Movie" art="/full" gridArt={gridArt} />);
    const preview = tiny(container);
    fireEvent.error(sharp(container)!);
    const original = sharp(container)!;
    expect(original.getAttribute("src")).toBe("/full");
    expect(tiny(container)).toBe(preview);
    fireEvent.load(original);
    rerender(<PosterCard title="Next" art="/next" gridArt={{ ...gridArt, thumbnail: "/small2", previewJpeg: "bmV4dA==" }} />);
    expect(original.isConnected).toBe(false);
    expect(tiny(container)?.src).toBe("data:image/jpeg;base64,bmV4dA==");
    expect(sharp(container)?.getAttribute("src")).toBe("/small2");
    fireEvent.error(sharp(container)!);
    fireEvent.error(sharp(container)!);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector('[style*="conic-gradient"]')).toBeTruthy();
    expect(container.textContent).toBe("Next");
  });

  it("uses the original at desktop widths and leaves ordinary cards on native lazy loading", () => {
    vi.stubGlobal("innerWidth", 1440);
    const { container, rerender } = render(<PosterCard title="Movie" art="/full" gridArt={gridArt} />);
    expect(sharp(container)?.getAttribute("src")).toBe("/full");
    rerender(<PosterCard title="Movie" art="/full" />);
    expect(tiny(container)).toBeNull();
    expect(sharp(container)?.getAttribute("loading")).toBe("lazy");
  });

  it("shares a near observer, starts only nearby originals on old servers and keeps loaded images on reversal", () => {
    const { observer, observe, intersect, unobserve } = observeGrid();
    const { container } = render(<>
      <PosterCard title="Movie" art="/full" gridArt={{}} />
      <PosterCard title="Next" art="/next" gridArt={{}} />
    </>);
    expect(observer).toHaveBeenCalledOnce();
    expect(observe).toHaveBeenCalledTimes(2);
    expect(sharp(container)).toBeNull();
    intersect(true, 1);
    const poster = sharp(container)!;
    expect(poster.getAttribute("src")).toBe("/next");
    expect(poster.getAttribute("loading")).toBe("eager");
    fireEvent.load(poster);
    expect(unobserve).toHaveBeenCalledWith(observe.mock.calls[1]![0]);
    intersect(false, 1);
    expect(sharp(container)).toBe(poster);
  });

  it("bounds concurrent decode hints without holding back any nearby images or queuing stale work", async () => {
    const { intersect } = observeGrid();
    const hint = vi.fn(() => Promise.resolve());
    Object.defineProperty(HTMLImageElement.prototype, "decode", { configurable: true, value: hint });
    const { container } = render(<>
      {Array.from({ length: 6 }, (_, i) => <PosterCard key={i} title="Movie" art={`/full/${i}`} gridArt={{}} />)}
    </>);
    intersect(true, 0, 1, 2, 3, 4);
    expect(container.querySelectorAll("img")).toHaveLength(5);
    expect(hint).toHaveBeenCalledTimes(3);
    intersect(false, 0, 1, 2, 3, 4);
    await act(async () => {});
    expect(hint).toHaveBeenCalledTimes(3);
    intersect(true, 5);
    expect(hint).toHaveBeenCalledTimes(4);
    expect(hint.mock.instances[3]).toBe(sharp(container));
  });

  it("shares pending linked readers, cancels the last on exit and never uses a replaced loader's result", async () => {
    const { intersect } = observeGrid();
    const acquire = vi.fn((_url: string, _signal: AbortSignal) => new Promise<Blob>(() => {}));
    const first = createArtworkLoader(() => true, acquire);
    const next = createArtworkLoader(() => true, async url => {
      if (url === "/small") throw new Error("missing");
      return new Blob(["full"]);
    });
    const revoke = vi.fn();
    vi.stubGlobal("URL", class extends URL {
      static override createObjectURL = () => "blob:full";
      static override revokeObjectURL = revoke;
    });
    const cards = (loader: typeof first) => (
      <ArtworkContext.Provider value={loader}>
        {[0, 1].map(i => <PosterCard key={i} title="Movie" art="/full" gridArt={{ ...gridArt, eager: false }} />)}
      </ArtworkContext.Provider>
    );
    const view = render(cards(first));
    expect(acquire).not.toHaveBeenCalled();
    intersect(true, 0, 1);
    expect(acquire).toHaveBeenCalledTimes(1);
    expect(acquire.mock.calls[0]?.[0]).toBe("/small");
    expect(sharp(view.container)).toBeNull();
    intersect(false, 0);
    expect(acquire.mock.calls[0]?.[1].aborted).toBe(false);
    intersect(false, 1);
    expect(acquire.mock.calls[0]?.[1].aborted).toBe(true);
    intersect(true, 0);
    view.rerender(cards(next));
    expect(acquire.mock.calls[1]?.[1].aborted).toBe(true);
    await waitFor(() => expect(sharp(view.container)?.src).toBe("blob:full"));
    view.rerender(cards(first));
    expect(sharp(view.container)).toBeNull();
    await waitFor(() => expect(revoke).toHaveBeenCalledWith("blob:full"));
  });
});
