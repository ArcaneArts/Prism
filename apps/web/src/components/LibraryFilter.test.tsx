// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { LibraryBrowseScope, LibraryDto } from "@prism/api-client";
import { PageActionsSlot } from "@prism/ui";
import { queryKeys } from "../lib/queries";
import { applyServerEvent } from "../lib/serverEvents";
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
vi.mock("../features/read/BookCard", () => ({
  BookCard: ({ book }: { book: { title: string } }) => <span>{book.title}</span>,
}));

describe("browse membership", () => {
  it("separates Watch and Listen podcasts and skips unfiltered sections", () => {
    expect(["home", "movies", "shows", "podcasts", "collections"].map(watchLibraryScope))
      .toEqual(["watch", "movies", "shows", "video_podcasts", null]);
    expect(listenLibraryScope("music", null)).toBe("listen");
    expect(listenLibraryScope("music", "podcasts")).toBe("audio_podcasts");
    expect(listenLibraryScope("music", "audiobooks")).toBe("audiobooks");
    for (const category of ["albums", "artists", "genres", "songs"] as const) {
      expect(listenLibraryScope("music", category)).toBe(category);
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

  it.each(["completion", "reset"])("updates a mounted Watch picker on first progress and %s", async (end) => {
    const a: LibraryDto = { ...other, content_type: "movies", sources: [], created_at: "today" };
    const b: LibraryDto = { ...a, id: "b", name: "Episodes", content_type: "tv" };
    qc.setQueryData(key("watch"), [a]);
    const fetchLibraries = vi.mocked(prismClient.getLibraries)
      .mockResolvedValueOnce([a, b]).mockResolvedValueOnce([a]).mockResolvedValueOnce([a, b]);
    const progress = (position_ms: number, completed = false) => applyServerEvent(qc, {
      type: "progress_synced", user_id: "viewer", item_id: "episode", position_ms, completed,
      percent_complete: position_ms / 10000,
    });
    render(<Picker scope="watch" />);
    expect(picker()).toBeNull();

    // An episode opened from search can be the only visible title in its library.
    progress(1000);
    await vi.waitFor(() => expect(picker()?.options.length).toBe(3));
    choose("b");
    expect(applied()).toBe("b");
    qc.setQueryData(queryKeys.watchHome("b"), { continue_watching: [{
      id: "episode", item_kind: "episode", client_tab: "watch", progress: { position_ms: 1000, completed: false },
    }] });
    progress(5000);
    expect(fetchLibraries).toHaveBeenCalledTimes(1);
    progress(end === "reset" ? 0 : 10000, end === "completion");
    await vi.waitFor(() => expect(picker()).toBeNull());
    expect(applied()).toBeUndefined();

    progress(1000);
    await vi.waitFor(() => expect(picker()?.value).toBe(""));
    expect(fetchLibraries.mock.calls).toEqual([["watch"], ["watch"], ["watch"]]);
  });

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

  it.each([
    ["albums", "artists"],
    ["albums", "genres"],
    ["albums", "songs"],
    ["songs", "albums"],
  ] as const)("drops a library present in %s but absent from %s", (from, to) => {
    qc.setQueryData(key(from), [mixed, other]);
    qc.setQueryData(key(to), [other, { id: "third", name: "Studio" }]);
    render(<Picker scope={listenLibraryScope("music", from)} />);
    choose("mixed");
    expect(applied()).toBe("mixed");
    render(<Picker scope={listenLibraryScope("music", to)} />);
    expect(applied()).toBeUndefined();
    expect(picker()?.value).toBe("");
    expect(Array.from(picker()!.options, (option) => option.value)).toEqual(["", "other", "third"]);
  });

  it("does not fetch on unrelated sections or reuse another profile's choices", () => {
    qc.setQueryData(key("albums"), [mixed, other]);
    render(<Picker scope="albums" />);
    choose("mixed");
    render(<Picker scope={null} />);
    expect(picker()).toBeNull();
    expect(applied()).toBeUndefined();
    expect(prismClient.getLibraries).not.toHaveBeenCalled();
    qc.setQueryData(queryKeys.restrictions(), { profile_id: "kids" });
    qc.setQueryData(key("albums", "kids"), [other]);
    render(<Picker scope="albums" />);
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

  it("keeps New shelf available and restores library and format only on return from a personal shelf", () => {
    const actions = document.createElement("div");
    const read = () => render(
      <PageActionsSlot.Provider value={actions}><LibrarySection onOpenBook={vi.fn()} /></PageActionsSlot.Provider>,
    );
    qc.setQueryData(key("read"), [mixed, other]);
    qc.setQueryData(queryKeys.bookshelves(), []);
    for (const id of [null, "mixed"]) {
      qc.setQueryData(queryKeys.readHome(id), {
        all_books: [], recent_epubs: [], pending_count: 42,
        book_counts: id ? { all: 3, epub: 3, pdf: 0, comic: 0 } : { all: 10, epub: 3, pdf: 6, comic: 1 },
      });
      qc.setQueryData(queryKeys.books(null, id), { pages: [[]], pageParams: [0] });
    }
    qc.setQueryData(queryKeys.books("epub", "mixed"), { pages: [[{ id: "e", title: "My EPUB" }]], pageParams: [0] });
    read();
    expect(actions.querySelector('[data-testid="new-shelf-open"]')).toBeTruthy();
    expect(container.querySelector('[data-testid="bookshelves"]')).toBeNull();
    expect(container.textContent).not.toContain("pending");
    choose("mixed");
    expect(container.textContent).toContain("All 3");
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="read-filter-epub"]')!.click());
    expect(container.textContent).toContain("My EPUB");
    qc.setQueryData(queryKeys.bookshelves(), [{ id: "s", name: "Favorites", item_count: 2 }]);
    qc.setQueryData(queryKeys.bookshelf("s"), { items: [
      { id: "p", title: "Shelf PDF", ebook_format: "pdf", library_id: "other" },
      { id: "c", title: "Shelf comic", ebook_format: "cbz", library_id: "other" },
    ] });
    read();
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="shelf-chip-Favorites"]')!.click());
    expect(picker()).toBeNull();
    expect(container.querySelector('[data-testid^="read-filter-"]')).toBeNull();
    expect(container.textContent).toContain("Shelf PDF");
    expect(container.textContent).toContain("Shelf comic");
    expect(container.textContent).not.toContain("My EPUB");
    flushSync(() => container.querySelector<HTMLButtonElement>('[data-testid="shelf-chip-all"]')!.click());
    expect(picker()?.value).toBe("mixed");
    expect(container.querySelector('[data-testid="read-filter-epub"]')?.getAttribute("aria-checked")).toBe("true");
    expect(container.textContent).toContain("All 3");
    expect(container.textContent).toContain("My EPUB");
    expect(container.textContent).not.toContain("Shelf PDF");
  });
});
