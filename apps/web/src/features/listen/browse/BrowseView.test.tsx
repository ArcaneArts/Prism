// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ListenHomeResponse, MediaItemSummaryDto } from "@prism/api-client";
import { useAudioStore } from "../../../lib/audioStore";
import { BrowseView } from "./BrowseView";

const item = (kind: string, title: string) => ({ id: title, title, item_kind: kind }) as MediaItemSummaryDto;
const album = item("album", "Shorelines");
const book = item("audiobook", "Through the Narrows");
const episode = item("podcast_episode", "Night Signals");

function overview(data: Partial<ListenHomeResponse>) {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const home: ListenHomeResponse = {
    recent_albums: [], recent_tracks: [], recent_audiobooks: [], recent_audio_podcasts: [],
    continue_listening: [], pending_count: 0, ...data,
  };
  const container = document.createElement("div");
  const root = createRoot(container);
  const queries = new QueryClient();
  const onOpenAudiobook = vi.fn();
  flushSync(() => root.render(
    <QueryClientProvider client={queries}>
      <BrowseView
        home={home} libraryId="selected" category={null} onCategory={vi.fn()}
        onOpenAlbum={vi.fn()} onOpenArtist={vi.fn()} onOpenAudiobook={onOpenAudiobook}
        onOpenGenre={vi.fn()} onOpenPlaylist={vi.fn()}
      />
    </QueryClientProvider>,
  ));
  return {
    panel: container.querySelector<HTMLElement>('[role="tabpanel"]')!,
    onOpenAudiobook,
    dispose: () => { root.unmount(); queries.clear(); },
  };
}

describe("Listen Overview", () => {
  let view: ReturnType<typeof overview>;
  afterEach(() => {
    view?.dispose();
    useAudioStore.setState(useAudioStore.getInitialState(), true);
    vi.unstubAllGlobals();
  });

  it("shows music without empty spoken sections", () => {
    view = overview({ recent_albums: [album] });
    expect(view.panel.textContent).toContain(album.title);
    expect(view.panel.textContent).not.toMatch(/audiobook|podcast|No audio/i);
  });

  it("shows songs even when the library has no albums", () => {
    view = overview({ recent_tracks: [item("track", "First Light")] });
    expect(view.panel.textContent).toContain("First Light");
  });

  it("opens and resumes a book in an audiobook-only library", () => {
    const started = { ...book, progress: { position_ms: 12500, percent_complete: 0.25 } } as MediaItemSummaryDto;
    view = overview({ recent_audiobooks: [started] });
    expect(view.panel.textContent).not.toMatch(/No music|No audio/);
    view.panel.querySelector<HTMLButtonElement>(`[data-testid="audio-card-${book.title}"]`)!.click();
    expect(view.onOpenAudiobook).toHaveBeenCalledWith(started);
    view.panel.querySelector<HTMLButtonElement>(`[data-testid="audio-card-${book.title}-play"]`)!.click();
    expect(useAudioStore.getState()).toMatchObject({ isPlaying: true, positionMs: 12500, queue: [{ id: book.id }] });
  });

  it("plays the chosen episode in a podcast-only library", () => {
    view = overview({ recent_audio_podcasts: [item("podcast_episode", "First"), episode] });
    expect(view.panel.textContent).not.toMatch(/No music|No audio/);
    view.panel.querySelector<HTMLButtonElement>(`[aria-label="Play ${episode.title}"]`)!.click();
    expect(useAudioStore.getState()).toMatchObject({ isPlaying: true, currentIndex: 1 });
    expect(useAudioStore.getState().queue[1]?.id).toBe(episode.id);
  });

  it("keeps albums first and previews both spoken categories without their full lists", async () => {
    view = overview({
      recent_albums: [album],
      recent_audiobooks: Array.from({ length: 10 }, (_, i) => item("audiobook", `Book ${i}`)),
      recent_audio_podcasts: Array.from({ length: 10 }, (_, i) => item("podcast_episode", `Episode ${i}`)),
    });
    expect(view.panel.querySelector("h2")?.textContent).toBe("Recent albums");
    await vi.waitFor(() => expect(view.panel.textContent).toContain("Episode 0"));
    expect(view.panel.textContent).toContain("Book 0");
    expect(view.panel.textContent).not.toMatch(/Book 9|Episode 9/);
  });

  it("shows one neutral empty state when nothing is available", () => {
    view = overview({});
    expect(view.panel.textContent).toBe("No audio yet");
  });
});
