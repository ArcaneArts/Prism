// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { bindNativeHlsTimeline } from "@prism/player";
import { useSpatialNav } from "../features/tv/useSpatialNav";
import { VideoControls } from "./VideoControls";

vi.mock("../lib/queries", () => ({ useTrickplay: () => ({}) }));

class TestTracks extends EventTarget {
  length = 0;
  [key: number]: Partial<TextTrack>;
}

function TvNavigation({ onBack }: { onBack: () => boolean }) {
  useSpatialNav({ enabled: true, scopeSelector: '[data-testid="video-controls"]', onBack });
  return null;
}

function press(key: string) {
  flushSync(() => {
    document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  });
}

describe("HTML5 controls", () => {
  let container: HTMLDivElement;
  let root: Root;
  let video: HTMLVideoElement;
  let tracks: TestTracks;
  const byId = (id: string) => container.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
  const advance = (ms: number) => flushSync(() => vi.advanceTimersByTime(ms));
  const fire = (el: EventTarget, event: string) =>
    flushSync(() => { el.dispatchEvent(new Event(event, { bubbles: true })); });
  const mount = (tv?: { first: boolean; onBack: () => boolean }) => {
    const navigation = tv && <TvNavigation onBack={tv.onBack} />;
    flushSync(() => {
      root.render(<>
        {tv?.first && navigation}
        <VideoControls video={video} header={null} actions={null} preferences={null}
          startPositionMs={0} marks={[{ atMs: 40_000 }]} cues={[]} onSeekWhileLoading={vi.fn()} />
        {!tv?.first && navigation}
      </>);
    });
    fire(video, "loadedmetadata");
  };

  beforeEach(() => {
    vi.useFakeTimers();
    container = document.body.appendChild(document.createElement("div"));
    root = createRoot(container);
    video = document.createElement("video");
    tracks = new TestTracks();
    Object.defineProperties(video, {
      textTracks: { value: tracks },
      paused: { value: false, configurable: true },
      readyState: { value: 4 },
      duration: { value: 120 },
    });
    video.currentTime = 20;
  });

  afterEach(() => {
    root.unmount();
    container.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("routes Space to playback and returns focus to the opener on close", () => {
    const opener = document.body.appendChild(document.createElement("button"));
    opener.focus();
    const pause = vi.spyOn(video, "pause").mockImplementation(() => {});
    mount();
    expect(document.activeElement).toBe(byId("video-controls"));
    press(" ");
    expect(pause).toHaveBeenCalledOnce();
    flushSync(() => root.render(null));
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  it("returns pointer focus to the stage before Space can activate a hidden skip button", () => {
    mount();
    const pause = vi.spyOn(video, "pause").mockImplementation(() => {});
    const skip = byId("video-skip-forward");
    fire(skip, "pointerdown");
    flushSync(() => skip.focus());
    fire(skip, "pointerup");
    skip.click();
    expect(video.currentTime).toBe(30);
    advance(3500);
    expect(document.activeElement).toBe(byId("video-controls"));
    press(" ");
    expect(pause).toHaveBeenCalledOnce();
    expect(video.currentTime).toBe(30);
  });

  it.each([true, false])("separates TV navigation from seeking and dismisses settings first (TV first: %s)", first => {
    const onBack = vi.fn(() => true);
    mount({ first, onBack });
    const timeline = byId("trickplay-scrub");
    const play = byId("video-play-toggle");
    const mute = container.querySelector<HTMLButtonElement>('button[aria-label="Mute"]')!;
    const settings = byId("video-settings-btn");
    // Give jsdom three focusable rows and two adjacent actions on the last row.
    const place = (el: HTMLElement, x: number, y: number) => {
      el.getBoundingClientRect = () => new DOMRect(x, y, 44, 44);
      el.scrollIntoView = vi.fn();
    };
    place(play, 100, 0);
    place(timeline, 100, 60);
    place(mute, 100, 120);
    place(settings, 160, 120);
    timeline.focus();
    press("ArrowRight");
    expect(document.activeElement).toBe(timeline);
    expect(video.currentTime).toBe(25);
    press("ArrowLeft");
    expect(video.currentTime).toBe(20);
    press("ArrowUp");
    expect(document.activeElement).toBe(play);
    expect(video.currentTime).toBe(20);
    press("ArrowDown");
    expect(document.activeElement).toBe(timeline);
    press("ArrowDown");
    expect(document.activeElement).toBe(mute);
    expect(video.currentTime).toBe(20);
    press("ArrowRight");
    expect(document.activeElement).toBe(settings);
    expect(video.currentTime).toBe(20);
    advance(3500);
    expect(byId("video-controls").dataset.visible).toBe("true");
    flushSync(() => settings.click());
    expect(settings.getAttribute("aria-expanded")).toBe("true");
    press("Escape");
    expect(settings.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(settings);
    expect(onBack).not.toHaveBeenCalled();
    press("Escape");
    expect(onBack).toHaveBeenCalledOnce();
  });

  it("adjusts desktop volume without touching playback during capability detection", () => {
    const setVolume = vi.spyOn(video, "volume", "set");
    mount();
    expect(setVolume).not.toHaveBeenCalled();
    const range = container.querySelector<HTMLInputElement>('input[type="range"]')!;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    setter.call(range, "0.4");
    fire(range, "input");
    expect(video.volume).toBeCloseTo(0.4);
  });

  it("keeps mute and omits the slider when the browser ignores volume writes", () => {
    vi.spyOn(HTMLMediaElement.prototype, "volume", "set").mockImplementation(() => {});
    mount();
    expect(container.querySelector('input[type="range"]')).toBeNull();
    container.querySelector<HTMLButtonElement>('button[aria-label="Mute"]')!.click();
    expect(video.muted).toBe(true);
  });

  it("offers one direct timeline without thumbnails and handles each arrow exactly once", () => {
    mount();
    expect(container.querySelectorAll('[role="slider"]')).toHaveLength(1);
    expect(byId("scrub-mark")).toBeTruthy();
    const bar = byId("trickplay-scrub");
    expect(bar.getAttribute("aria-valuetext")).toBe("0:20 of 2:00");
    const seek = vi.spyOn(video, "currentTime", "set");
    flushSync(() => { bar.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })); });
    expect(seek).toHaveBeenCalledExactlyOnceWith(25);
    expect(byId("video-elapsed").textContent).toBe("0:25");
    expect(byId("video-duration").textContent).toBe("2:00");
  });

  it("uses absolute file time for the clocks and jumps across a converted stream boundary", () => {
    const reopen = vi.fn();
    bindNativeHlsTimeline(video, { startMs: 60_000, targetMs: 65_000, durationMs: 180_000,
      signal: new AbortController().signal, reopen });
    fire(video, "canplay");
    mount();
    expect(byId("video-elapsed").textContent).toBe("1:05");
    expect(byId("video-duration").textContent).toBe("3:00");
    byId("video-skip-back").click();
    expect(reopen).toHaveBeenCalledWith(55_000);
    byId("video-skip-forward").click();
    expect(reopen).toHaveBeenCalledWith(75_000);
  });

  it("hides through time updates, wakes on tap and waits for pointer release, pause and keyboard focus", () => {
    mount();
    const overlay = byId("video-controls");
    flushSync(() => byId("video-play-toggle").focus());
    for (let i = 0; i < 16; i++) {
      advance(250);
      fire(video, "timeupdate");
    }
    expect(overlay.dataset.visible).toBe("false");
    fire(overlay, "pointerdown");
    fire(overlay, "pointerup");
    flushSync(() => overlay.focus());
    expect(overlay.dataset.visible).toBe("false");
    flushSync(() => overlay.click());
    expect(overlay.dataset.visible).toBe("true");
    fire(overlay, "pointerdown");
    advance(5000);
    expect(overlay.dataset.visible).toBe("true");
    fire(window, "pointercancel");
    advance(5000);
    expect(overlay.dataset.visible).toBe("false");
    flushSync(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab" }));
      byId("video-play-toggle").focus();
    });
    advance(5000);
    expect(overlay.dataset.visible).toBe("true");
    flushSync(() => byId("video-play-toggle").blur());
    advance(5000);
    expect(overlay.dataset.visible).toBe("false");
    Object.defineProperty(video, "paused", { value: true });
    fire(video, "pause");
    advance(5000);
    expect(overlay.dataset.visible).toBe("true");
  });

  it("tracks caption additions, changes and removals without disabling metadata", () => {
    mount();
    expect(byId("video-captions")).toBeNull();
    tracks[0] = { kind: "metadata", mode: "hidden" };
    tracks[1] = { kind: "captions", mode: "showing", label: "English" };
    tracks[2] = { kind: "subtitles", mode: "disabled", label: "French" };
    tracks.length = 3;
    fire(tracks, "addtrack");
    const select = byId("video-captions") as HTMLSelectElement;
    expect(Array.from(select.options, o => o.text)).toEqual(["Off", "English", "French"]);
    select.value = "1";
    fire(select, "change");
    fire(tracks, "change");
    expect(tracks[1].mode).toBe("disabled");
    expect(tracks[2].mode).toBe("showing");
    expect(select.value).toBe("1");
    select.value = "-1";
    fire(select, "change");
    expect(tracks[2].mode).toBe("disabled");
    expect(tracks[0].mode).toBe("hidden");
    tracks.length = 1;
    fire(tracks, "removetrack");
    expect(byId("video-captions")).toBeNull();
  });
});
