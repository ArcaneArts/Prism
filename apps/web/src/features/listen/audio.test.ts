import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaItemSummaryDto } from "@prism/api-client";

const { listListenItems } = vi.hoisted(() => ({ listListenItems: vi.fn() }));
vi.mock("../../lib/store", () => ({ prismClient: { listListenItems }, useAuthStore: vi.fn() }));

import { useAudioStore } from "../../lib/audioStore";
import { playListed } from "./audio";

const song = (id: string) => ({ id, title: id, item_kind: "track" }) as MediaItemSummaryDto;
const queued = () => useAudioStore.getState().queue.map((entry) => entry.id);
const songs = { kind: "track" as const, libraryId: "lib", items: [song("a"), song("b")] };

describe("playListed", () => {
  beforeEach(() => {
    listListenItems.mockReset();
    useAudioStore.setState(useAudioStore.getInitialState(), true);
  });

  it("starts the loaded songs at once and queues the ones after them", async () => {
    let arrive = (_: MediaItemSummaryDto[]) => {};
    listListenItems.mockReturnValue(new Promise<MediaItemSummaryDto[]>((resolve) => (arrive = resolve)));
    playListed({ ...songs, hasMore: true }, 1);
    expect(queued()).toEqual(["a", "b"]);
    expect(useAudioStore.getState()).toMatchObject({ currentIndex: 1, isPlaying: true });
    expect(listListenItems).toHaveBeenCalledWith("track", { libraryId: "lib", genre: undefined, offset: 2, limit: 1000 });
    useAudioStore.getState().enqueue({ id: "later", title: "later", itemKind: "track" });
    arrive([song("b"), song("c")]);
    await vi.waitFor(() => expect(queued()).toEqual(["a", "b", "later", "c"]));
    expect(useAudioStore.getState().currentIndex).toBe(1);
  });

  it("leaves another queue alone, and keeps playing when the rest can't be fetched", async () => {
    let arrive = (_: MediaItemSummaryDto[]) => {};
    listListenItems.mockReturnValueOnce(new Promise<MediaItemSummaryDto[]>((resolve) => (arrive = resolve)));
    playListed({ ...songs, hasMore: true });
    playListed({ ...songs, items: [song("x")], hasMore: false });
    arrive([song("c")]);
    await Promise.resolve();
    expect(queued()).toEqual(["x"]);

    listListenItems.mockRejectedValueOnce(new Error("offline"));
    playListed({ ...songs, hasMore: true });
    await new Promise((resolve) => setTimeout(resolve));
    expect(queued()).toEqual(["a", "b"]);
  });
});
