// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { MediaItemSummaryDto } from "@prism/api-client";
import * as ui from "@prism/ui";
import { WatchTab } from "../../components/WatchTab";
import { goBack, useDetailStore } from "../../lib/detailStore";
import { setPageContent, pageTransition } from "../../lib/pageTransition";
import { queryKeys } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { artUrl } from "../detail/parts";
import { Grid, rowWindow } from "./Grid";

const movie = (n: number): MediaItemSummaryDto => ({
  added_at: "", client_tab: "watch", identification_state: "matched", library_id: "fixture",
  id: `id-${n}`, title: `Film ${n}`, item_kind: "movie", poster_artifact_id: `poster-${n}`,
});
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

  // jsdom has no layout. Exercise the real document listeners with the grid's resolved
  // CSS tracks, including the zero-width interval while the detail page covers it.
  function phoneGrid() {
    const grid = container.querySelector<HTMLElement>("[data-watch-grid]")!;
    vi.stubGlobal("innerHeight", 956);
    vi.stubGlobal("scrollY", 0);
    const rect = vi.spyOn(grid, "getBoundingClientRect").mockImplementation(() =>
      new DOMRect(0, 162 - window.scrollY, container.hidden ? 0 : 416, 0));
    grid.style.gridTemplateColumns = "130.66px 130.66px 130.66px";
    grid.style.rowGap = "12px";
    const resize = () => window.dispatchEvent(new Event("resize"));
    const scroll = (y: number) => {
      window.scrollY = y;
      window.dispatchEvent(new Event("scroll"));
    };
    resize();
    return { grid, rect, resize, scroll };
  }

  it("clamps bounce and short lists, and covers both sides of a partial viewport", () => {
    const phone = { top: 162, height: 956, pitch: 208, columns: 3, gap: 12 };
    expect(rowWindow(phone, -200, 100)).toEqual({ start: 0, end: 8 });
    expect(rowWindow(phone, 162 + 20 * 208 - 1, 100)).toEqual({ start: 16, end: 28 });
    expect(rowWindow(phone, 1e6, 100)).toEqual({ start: 96, end: 100 });
    expect(rowWindow(phone, 1e6, 1)).toEqual({ start: 0, end: 1 });
  });

  it("renders only the viewport and overscan at item 10,000, then just one incoming row", () => {
    const poster = vi.spyOn(ui, "PosterCard");
    const pages = Array.from({ length: 100 }, (_, p) => ({
      total: 12000, genres: [], decades: [], items: Array.from({ length: 120 }, (_, i) => movie(p * 120 + i)),
    }));
    queries.setQueryData(["movies", params], { pages, pageParams: pages.map((_, i) => i * 120) });
    render("movies");
    const { grid, rect, scroll } = phoneGrid();
    expect(poster).toHaveBeenCalledTimes(24);
    poster.mockClear();
    rect.mockClear();
    const y = 162 + 3333 * 208;
    scroll(y);
    const title = grid.querySelector('[data-testid="media-card-Film 9999"]');
    expect(title).not.toBeNull();
    expect(grid.querySelectorAll("[data-card-text]")).toHaveLength(36);
    expect(poster).toHaveBeenCalledTimes(36);
    expect(grid.classList.contains("prism-stagger")).toBe(false);
    expect(grid.firstElementChild).toHaveProperty("style.height", `${3330 * 208 - 12}px`);
    expect(grid.lastElementChild).toHaveProperty("style.height", `${(4000 - 3342) * 208 - 12}px`);
    poster.mockClear();
    for (let i = 1; i < 208; i++) scroll(y + i);
    expect(poster).not.toHaveBeenCalled();
    scroll(y + 208);
    expect(poster).toHaveBeenCalledTimes(3);
    expect(rect).not.toHaveBeenCalled();
    expect(grid.querySelector('[data-testid="media-card-Film 9999"]')).toBe(title);
    scroll(0);
    expect(grid.classList.contains("prism-stagger")).toBe(false);
  });

  it("moves the sentinel by the added height without touching the viewport, then reflows and shrinks", () => {
    const page = (start: number) => ({
      items: Array.from({ length: 120 }, (_, i) => movie(start + i)), genres: [], decades: [], total: 1000,
    });
    const card = vi.fn((item: MediaItemSummaryDto) => <button>{item.title}</button>);
    const mount = (pages: ReturnType<typeof page>[]) => flushSync(() => root.render(
      <Grid pages={pages} card={card}><div data-testid="end" /></Grid>,
    ));
    const pages = [page(0), page(120), page(240)];
    mount(pages);
    const { grid, rect, scroll, resize } = phoneGrid();
    scroll(162 + 95 * 208);
    const sentinel = grid.lastElementChild;
    const trailingHeight = () => parseFloat((sentinel!.previousElementSibling as HTMLElement).style.height);
    const before = trailingHeight();
    card.mockClear();
    mount([...pages, page(360)]);
    expect(card).not.toHaveBeenCalled();
    expect(grid.lastElementChild).toBe(sentinel);
    expect(trailingHeight() - before).toBe(40 * 208);
    grid.style.gridTemplateColumns = "180px 180px 180px 180px 180px 180px";
    grid.style.rowGap = "16px";
    rect.mockReturnValue(new DOMRect(0, 162 - window.scrollY, 1160, 0));
    resize();
    expect(grid.firstElementChild).toHaveProperty("style.height", `${(Math.floor(95 * 208 / 286) - 2) * 286 - 16}px`);
    expect(grid.querySelector("[aria-posinset='415']")).not.toBeNull();
    mount([{ ...page(0), items: [movie(212), movie(4)] }]);
    expect(grid.textContent).toBe("Film 212Film 4");
    expect(grid.querySelector("[aria-hidden]")).toBeNull();
  });

  it.each([["shows", "series"], ["podcasts", "podcast_episode"]] as const)(
    "retains the deep %s window through hidden detail scroll and a pre-paint return", async (section, kind) => {
      vi.stubGlobal("requestAnimationFrame", vi.fn());
      vi.spyOn(window, "scrollTo").mockImplementation((options: ScrollToOptions | number) => {
        if (typeof options === "object") window.scrollY = options.top ?? 0;
      });
      queries.setQueryData(queryKeys.watchHome(null), {});
      queries.setQueryData(queryKeys.watchItems(kind, null), {
        pages: [Array.from({ length: 999 }, (_, i) => ({ ...movie(i), item_kind: kind }))], pageParams: [0],
      });
      render(section);
      const { grid, scroll, resize } = phoneGrid();
      const y = 162 + 280 * 208;
      scroll(y);
      const selected = grid.querySelector<HTMLButtonElement>('[data-testid="media-card-Film 840"]')!;
      flushSync(() => selected.click());
      expect(useDetailStore.getState().stack[0]).toMatchObject({ kind: "item", id: "id-840" });
      container.hidden = true;
      scroll(0);
      resize();
      scroll(2000);
      expect(grid.contains(selected)).toBe(true);
      container.hidden = false;
      useDetailStore.getState().pop();
      await Promise.resolve();
      expect(window.scrollY).toBe(y);
      resize();
      expect(grid.contains(selected)).toBe(true);
      expect(grid.querySelectorAll("[data-card-text]")).toHaveLength(36);
    },
  );

  it("pins a keyboard or open menu row without retaining the intervening titles", () => {
    const items = Array.from({ length: 600 }, (_, i) => movie(i));
    flushSync(() => root.render(<Grid items={items} card={(item) => <button aria-haspopup="menu">{item.title}</button>} />));
    const { grid, scroll } = phoneGrid();
    const button = grid.querySelector("button")!;
    button.focus();
    scroll(25000);
    expect(document.activeElement).toBe(button);
    expect(grid.querySelectorAll("button")).toHaveLength(39);
    button.scrollIntoView = () => { window.scrollY = 0; };
    button.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true }));
    expect(grid.querySelector('[aria-posinset="4"]')).not.toBeNull();
    button.blur();
    button.setAttribute("aria-expanded", "true");
    scroll(30000);
    expect(grid.contains(button)).toBe(true);
    button.setAttribute("aria-expanded", "false");
    scroll(31000);
    expect(grid.contains(button)).toBe(false);
  });

  it("keeps the New collection draft and focus on resize, then releases the card on dismissal", () => {
    queries.setQueryData(queryKeys.restrictions(), { profile_id: null });
    queries.setQueryData(queryKeys.collections(), []);
    const items = Array.from({ length: 240 }, (_, i) => movie(i + 1));
    queries.setQueryData(["movies", params], { pages: [{ total: items.length, items }], pageParams: [0] });
    render("movies");
    const { grid, rect, resize, scroll } = phoneGrid();
    const desktop = (width: number) => {
      grid.style.gridTemplateColumns = Array(6).fill(`${(width - 80) / 6}px`).join(" ");
      grid.style.rowGap = "16px";
      rect.mockImplementation(() => new DOMRect(0, 162 - window.scrollY, width, 0));
      resize();
    };
    desktop(1040);
    scroll(162 + 18 * 256 - 220);
    const trigger = grid.querySelector<HTMLButtonElement>('[data-testid="add-to-collection-Film 109"]')!;
    flushSync(() => trigger.click());
    flushSync(() => document.querySelector<HTMLButtonElement>('[data-testid="add-to-new-collection"]')!.click());
    const input = document.querySelector<HTMLInputElement>('[data-testid="new-collection-name"]')!;
    flushSync(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "Weekend shows");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(input);
    desktop(790);
    expect(document.activeElement).toBe(input);
    expect(input.value).toBe("Weekend shows");
    expect(grid.contains(trigger)).toBe(true);
    expect(grid.querySelectorAll('[role="listitem"]')).toHaveLength(78);

    flushSync(() => document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(input.isConnected).toBe(false);
    scroll(window.scrollY + 300);
    expect(grid.contains(trigger)).toBe(false);
    expect(grid.querySelectorAll('[role="listitem"]')).toHaveLength(72);
  });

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
      <Grid items={Array.from({ length: 30 }, (_, i) => movie(i))} card={(item) => item.title} />,
    ));
    const grid = container.firstElementChild!;
    expect(grid.classList.contains("prism-stagger")).toBe(true);
    expect(grid.className).not.toMatch(/content-visibility|contain-intrinsic-size/);
    expect(grid.querySelectorAll('[role="listitem"]')).toHaveLength(18);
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

  it("skips the final mobile Back animation and restores the retained grid position synchronously", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(max-width: 767px)" }));
    vi.spyOn(window, "scrollTo").mockImplementation((options: ScrollToOptions | number) => {
      if (typeof options === "object") window.scrollY = options.top ?? 0;
    });
    queries.setQueryData(["movies", params], {
      pages: [{ total: 30, genres: [], decades: [], items: Array.from({ length: 30 }, (_, i) => movie(i)) }],
      pageParams: [0],
    });
    render("movies");
    const { grid } = phoneGrid();
    for (const child of grid.children) Object.assign(child, { getAnimations: () => [] });
    const content = container;
    setPageContent(content);
    // Leave a running entrance behind to prove Back cleans it before exposing the grid.
    pageTransition("forward", () => {});
    expect(content.classList.contains("prism-page-in-forward")).toBe(true);
    const y = 650;
    useDetailStore.setState({ stack: [{ kind: "me" }], rootScrollY: y });

    goBack();

    expect(useDetailStore.getState().stack).toHaveLength(0);
    expect(content.classList.contains("prism-page-in-back")).toBe(false);
    expect(content.classList.contains("prism-page-in-forward")).toBe(false);
    expect(grid.isConnected).toBe(true);
    await Promise.resolve();
    expect(window.scrollY).toBe(y);
    setPageContent(null);
  });

  it.each([
    ["top of the grid", 0, true],
    ["desktop fine pointer", 650, false],
  ])("keeps the Back animation for %s", (path, rootScrollY, narrow) => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(max-width: 767px)" && narrow }));
    vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    const content = document.body.appendChild(document.createElement("main"));
    content.innerHTML = '<div data-watch-grid=""></div>';
    setPageContent(content);
    useDetailStore.setState({ stack: [{ kind: "me" }], rootScrollY });

    goBack();

    expect(content.classList.contains("prism-page-in-back")).toBe(true);
    setPageContent(null);
    content.remove();
  });
});
