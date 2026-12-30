// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { LibraryBrowseScope } from "@prism/api-client";
import { PageActionsSlot } from "@prism/ui";
import { queryKeys } from "../lib/queries";
import { prismClient } from "../lib/store";
import { LibrarySection } from "../features/read/LibrarySection";
import { LibraryFilter, listenLibraryScope, useLibraryFilter, watchLibraryScope } from "./LibraryFilter";

vi.mock("../lib/store", () => ({
  useAuthStore: (select: (state: unknown) => unknown) =>
    select({ serverUrl: "worker", user: { id: "viewer" }, accessToken: "signed-in" }),
  prismClient: {
    getLibraries: vi.fn(() => new Promise(() => {})),
    getRestrictions: vi.fn(() => new Promise(() => {})),
  },
}));
vi.mock("../features/read/BookCard", () => ({ BookCard: () => null }));

describe("browse membership", () => {
  it("separates Watch and Listen podcasts and skips unfiltered sections", () => {
    expect(["home", "movies", "shows", "podcasts", "collections"].map(watchLibraryScope))
      .toEqual(["watch", "movies", "shows", "video_podcasts", null]);
    expect(listenLibraryScope("music", null)).toBe("listen");
    expect(listenLibraryScope("music", "podcasts")).toBe("audio_podcasts");
    expect(listenLibraryScope("music", "audiobooks")).toBe("audiobooks");
    for (const category of ["albums", "artists", "genres", "songs"] as const) {
      expect(listenLibraryScope("music", category)).toBe("music");
    }
    expect(listenLibraryScope("playlists", "albums")).toBeNull();
    expect(listenLibraryScope("queue", null)).toBeNull();
  });
});

function Picker({ scope }: { scope: LibraryBrowseScope | null }) {
  const filter = useLibraryFilter(scope);
  return <div data-library={filter.value}><LibraryFilter {...filter} /></div>;
}

const mixed = { id: "mixed", name: "Family", content_type: "tv" };
const other = { id: "other", name: "Archive" };
const key = (scope: LibraryBrowseScope, profile: string | null = null) =>
  queryKeys.browseLibraries(scope, "worker", "viewer", profile);

describe("library picker", () => {
  let qc: QueryClient;
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    qc = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
    qc.setQueryData(queryKeys.restrictions(), { profile_id: null });
    qc.setQueryData(queryKeys.libraries(), [mixed, other, { id: "empty", name: "Empty" }]);
    container = document.createElement("div");
    root = createRoot(container);
  });

  afterEach(() => {
    root.unmount();
    qc.clear();
    vi.clearAllMocks();
  });

  const render = (view: React.ReactNode) =>
    flushSync(() => root.render(<QueryClientProvider client={qc}>{view}</QueryClientProvider>));
  const picker = () => container.querySelector("select");
  const applied = () => container.querySelector("[data-library]")?.getAttribute("data-library");
  function choose(value: string) {
    const select = picker()!;
    select.value = value;
    flushSync(() => select.dispatchEvent(new Event("change", { bubbles: true })));
  }

  it("uses only scoped results and preserves a valid choice across a loading scope", () => {
    qc.setQueryData(key("watch"), [mixed, other]);
    render(<Picker scope="watch" />);
    expect(picker()?.labels?.[0]?.textContent).toContain("Library");
    expect(Array.from(picker()!.options, (option) => option.text)).toEqual(["All libraries", "Family", "Archive"]);
    choose("mixed");
    expect(applied()).toBe("mixed");

    render(<Picker scope="movies" />);
    expect(prismClient.getLibraries).toHaveBeenCalledWith("movies");
    expect(picker()).toBeNull();
    expect(applied()).toBeUndefined();
    qc.setQueryData(key("movies"), [other, mixed]);
    render(<Picker scope="movies" />);
    expect(picker()?.value).toBe("mixed");
    expect(applied()).toBe("mixed");
    choose("");
    expect(applied()).toBeUndefined();
  });

  it.each([[], [mixed], [other, { id: "new", name: "New" }]].map((rows) => ({ rows })))(
    "drops an invalid or hidden choice when membership changes to $rows", ({ rows }) => {
      qc.setQueryData(key("shows"), [mixed, other]);
      render(<Picker scope="shows" />);
      choose("mixed");
      qc.setQueryData(key("shows"), rows);
      render(<Picker scope="shows" />);
      expect(Boolean(picker())).toBe(rows.length > 1);
      expect(applied()).toBeUndefined();
      qc.setQueryData(key("shows"), [mixed, other]);
      render(<Picker scope="shows" />);
      expect(picker()?.value).toBe("");
    },
  );

  it("requests scoped membership without reusing the main profile while restrictions load", () => {
    qc.removeQueries({ queryKey: queryKeys.restrictions() });
    qc.setQueryData(key("watch"), [mixed, other]);
    render(<Picker scope="watch" />);
    expect(prismClient.getLibraries).toHaveBeenCalledWith("watch");
    expect(picker()).toBeNull();
  });

  it("does not fetch on unrelated sections or reuse another profile's choices", () => {
    qc.setQueryData(key("music"), [mixed, other]);
    render(<Picker scope="music" />);
    choose("mixed");
    render(<Picker scope={null} />);
    expect(picker()).toBeNull();
    expect(applied()).toBeUndefined();
    expect(prismClient.getLibraries).not.toHaveBeenCalled();
    qc.setQueryData(queryKeys.restrictions(), { profile_id: "kids" });
    qc.setQueryData(key("music", "kids"), [other]);
    render(<Picker scope="music" />);
    expect(picker()).toBeNull();
    expect(applied()).toBeUndefined();
  });

  it("clears the Comics filter if a library change removes that option", () => {
    qc.setQueryData(key("read"), [mixed, other]);
    qc.setQueryData(queryKeys.bookshelves(), []);
    qc.setQueryData(queryKeys.readHome(null), { all_books: [], book_counts: { comic: 2 } });
    qc.setQueryData(queryKeys.readHome("mixed"), { all_books: [], book_counts: { comic: 0 } });
    for (const key of [queryKeys.books(null, null), queryKeys.books("comic", null), queryKeys.books(null, "mixed")]) {
      qc.setQueryData(key, { pages: [[]], pageParams: [0] });
    }
    render(<LibrarySection onOpenBook={vi.fn()} />);
    const comic = container.querySelector<HTMLButtonElement>('[data-testid="read-filter-comic"]')!;
    flushSync(() => comic.click());
    expect(comic.getAttribute("aria-checked")).toBe("true");
    choose("mixed");
    expect(container.contains(comic)).toBe(false);
    expect(container.querySelector('[data-testid="read-filter-all"]')?.getAttribute("aria-checked")).toBe("true");
  });

  it("keeps New shelf available, skips empty shelf navigation and unfilters shelf views", () => {
    const actions = document.createElement("div");
    const read = () => render(
      <PageActionsSlot.Provider value={actions}><LibrarySection onOpenBook={vi.fn()} /></PageActionsSlot.Provider>,
    );
    qc.setQueryData(key("read"), [mixed, other]);
    qc.setQueryData(queryKeys.bookshelves(), []);
    for (const id of [null, "mixed"]) {
      qc.setQueryData(queryKeys.readHome(id), { all_books: [], pending_count: 42, book_counts: { all: id ? 3 : 10 } });
      qc.setQueryData(queryKeys.books(null, id), { pages: [[]], pageParams: [0] });
    }
    read();
    expect(actions.querySelector('[data-testid="new-shelf-open"]')).toBeTruthy();
    expect(container.querySelector('[data-testid="bookshelves"]')).toBeNull();
    expect(container.textContent).not.toContain("pending");
    choose("mixed");
    expect(container.textContent).toContain("All 3");
    qc.setQueryData(queryKeys.bookshelves(), [{ id: "s", name: "Favorites", item_count: 0 }]);
    qc.setQueryData(queryKeys.bookshelf("s"), { items: [] });
    read();
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="shelf-chip-Favorites"]')!.click());
    expect(picker()).toBeNull();
    expect(container.textContent).toContain("All 10");
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="shelf-chip-all"]')!.click());
    expect(picker()?.value).toBe("mixed");
  });
});
