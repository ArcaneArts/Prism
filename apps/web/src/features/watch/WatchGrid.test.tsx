// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import * as ui from "@prism/ui";
import { WatchTab } from "../../components/WatchTab";
import { useDetailStore } from "../../lib/detailStore";
import { queryKeys } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { artUrl } from "../detail/parts";
import { Grid } from "./shelves";

const movie = (n: number) => ({ id: `id-${n}`, title: `Film ${n}`, item_kind: "movie", poster_artifact_id: `poster-${n}` });
const params = { sort: "title", order: "asc", unwatched: false, genre: null, decade: null };

describe("Watch grid", () => {
  let queries: QueryClient;
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    queries = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
    vi.spyOn(prismClient, "getLibraries").mockResolvedValue([]);
    container = document.body.appendChild(document.createElement("div"));
    root = createRoot(container);
  });

  afterEach(() => {
    root.unmount();
    container.remove();
    queries.clear();
    useDetailStore.setState(useDetailStore.getInitialState(), true);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  const render = (section: string) => flushSync(() => root.render(
    <QueryClientProvider client={queries}>
      <WatchTab section={section} onPlayItem={vi.fn()} />
    </QueryClientProvider>,
  ));

  it("joins each page by original poster and limits eager art to the first twelve across pages", () => {
    const poster = vi.spyOn(ui, "PosterCard");
    const page = { total: 13, genres: [], decades: [] };
    queries.setQueryData(["movies", params], {
      pages: [
        { ...page, items: Array.from({ length: 11 }, (_, i) => movie(i)), poster_previews: {
          "poster-0": { thumbnail_artifact_id: "small-0", preview_jpeg: "/9j/AA==" },
        } },
        { ...page, items: [movie(11), movie(12)], poster_previews: {
          "poster-12": { thumbnail_artifact_id: "small-12", preview_jpeg: "/9j/DA==" },
        } },
      ],
      pageParams: [0, 11],
    });
    render("movies");
    const cards = poster.mock.calls.map(([props]) => props);
    expect(cards).toHaveLength(13);
    expect(cards[0]).toMatchObject({
      art: artUrl("poster-0"), gridArt: { thumbnail: artUrl("small-0"), previewJpeg: "/9j/AA==", eager: true },
    });
    expect(cards[11]).toMatchObject({ art: artUrl("poster-11"), gridArt: { eager: true, thumbnail: undefined } });
    expect(cards[12]).toMatchObject({
      art: artUrl("poster-12"), gridArt: { thumbnail: artUrl("small-12"), previewJpeg: "/9j/DA==", eager: false },
    });

    // A different sort can return the same title first, even from an older worker.
    const last = container.querySelector('[data-testid="media-card-Film 12"]');
    expect(last).not.toBeNull();
    queries.setQueryData(["movies", { ...params, order: "desc" }], {
      pages: [{ ...page, total: 1, items: [movie(12)] }], pageParams: [0],
    });
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="movies-order"]')!.click());
    expect(poster.mock.lastCall?.[0]).toMatchObject({
      art: artUrl("poster-12"), gridArt: { eager: true, thumbnail: undefined, previewJpeg: undefined },
    });
    expect(container.querySelector('[data-testid="media-card-Film 12"]')).toBe(last);
  });

  it("uses the filtered response's poster and leaves titles without art on their generated cover", () => {
    const poster = vi.spyOn(ui, "PosterCard");
    const page = { total: 1, genres: [], decades: [], items: [movie(1)] };
    queries.setQueryData(["movies", params], { pages: [page], pageParams: [0] });
    queries.setQueryData(["movies", { ...params, unwatched: true }], {
      pages: [{
        ...page, total: 2,
        items: [{ ...movie(1), poster_artifact_id: "replacement" }, { ...movie(2), poster_artifact_id: null }],
        poster_previews: { replacement: { thumbnail_artifact_id: "small", preview_jpeg: "/9j/AQ==" } },
      }],
      pageParams: [0],
    });
    render("movies");
    poster.mockClear();
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="movies-unwatched"]')!.click());
    expect(poster.mock.calls.map(([props]) => props)).toMatchObject([
      { art: artUrl("replacement"), gridArt: { thumbnail: artUrl("small"), previewJpeg: "/9j/AQ==" } },
      { art: null, gridArt: { thumbnail: undefined, previewJpeg: undefined } },
    ]);
  });

  it("keeps array indices out of home shelf artwork", () => {
    const poster = vi.spyOn(ui, "PosterCard");
    queries.setQueryData(queryKeys.watchHome(null), { recent_movies: [movie(1), movie(2)], continue_watching: [], up_next: [] });
    render("home");
    expect(poster.mock.calls.map(([props]) => props)).toMatchObject([
      { art: artUrl("poster-1"), gridArt: undefined }, { art: artUrl("poster-2"), gridArt: undefined },
    ]);
  });

  it("keeps mounted rows paintable and finishes only the scrolled return's card entrances", async () => {
    vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    vi.stubGlobal("requestAnimationFrame", vi.fn());
    class Entrance {
      constructor(readonly animationName: string) {}
      finish = vi.fn();
    }
    vi.stubGlobal("CSSAnimation", Entrance);
    const card = new Entrance("prism-item-in");
    const other = new Entrance("prism-shimmer");
    flushSync(() => root.render(
      <Grid>{Array.from({ length: 30 }, (_, i) => <div key={i}>{i}</div>)}</Grid>,
    ));
    const grid = container.firstElementChild!;
    expect(grid.classList.contains("prism-stagger")).toBe(true);
    expect(grid.className).not.toMatch(/content-visibility|contain-intrinsic-size/);
    expect(grid.children).toHaveLength(18);
    for (const child of grid.children) Object.assign(child, { getAnimations: () => [card, other] });

    const { pop } = useDetailStore.getState();
    useDetailStore.setState({ stack: [{ kind: "me" }], rootScrollY: 0 });
    pop();
    await Promise.resolve();
    expect(card.finish).not.toHaveBeenCalled();
    useDetailStore.setState({ stack: [{ kind: "me" }], rootScrollY: 650 });
    pop();
    await Promise.resolve();
    expect(window.scrollTo).toHaveBeenLastCalledWith({ top: 650 });
    expect(card.finish).toHaveBeenCalledTimes(18);
    expect(other.finish).not.toHaveBeenCalled();
  });
});
