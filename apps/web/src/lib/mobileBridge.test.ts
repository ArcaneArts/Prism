import { beforeEach, describe, expect, it } from "vitest";
import { dispatchRemoteCommand } from "@prism/mobile-native";
import { useAudioStore } from "./audioStore";
import { audioRemoteCommandTarget, initMobileBridge } from "./mobileBridge";

describe("mobile bridge", () => {
  beforeEach(() => {
    useAudioStore.getState().playQueue(
      [{ id: "book-1", title: "Book", itemKind: "audiobook", durationMs: 600_000 }],
      0
    );
    useAudioStore.getState().clearSeekRequest();
  });

  it("is a no-op outside a native Capacitor shell", () => {
    expect(initMobileBridge()).toBe(false);
  });

  it("routes lock-screen 15s/30s skips into seek requests clamped to the item", () => {
    const store = useAudioStore.getState();
    store.setPositionMs(100_000);
    dispatchRemoteCommand(audioRemoteCommandTarget, { action: "skipForward", intervalSeconds: 30 });
    expect(useAudioStore.getState().seekRequestMs).toBe(130_000);
    dispatchRemoteCommand(audioRemoteCommandTarget, { action: "skipBackward", intervalSeconds: 15 });
    expect(useAudioStore.getState().seekRequestMs).toBe(115_000);
    useAudioStore.getState().setPositionMs(590_000);
    dispatchRemoteCommand(audioRemoteCommandTarget, { action: "skipForward", intervalSeconds: 30 });
    expect(useAudioStore.getState().seekRequestMs).toBe(600_000);
    dispatchRemoteCommand(audioRemoteCommandTarget, { action: "seek", positionMs: 42_000 });
    expect(useAudioStore.getState().seekRequestMs).toBe(42_000);
  });

  it("maps play/pause/toggle onto the persistent player", () => {
    dispatchRemoteCommand(audioRemoteCommandTarget, { action: "pause" });
    expect(useAudioStore.getState().isPlaying).toBe(false);
    dispatchRemoteCommand(audioRemoteCommandTarget, { action: "toggle" });
    expect(useAudioStore.getState().isPlaying).toBe(true);
  });
});
