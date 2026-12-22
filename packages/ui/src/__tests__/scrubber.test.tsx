import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Scrubber } from "../components/scrubber";
import { clockLabel, markRatios, scrubKeyTarget, scrubRatio, scrubTimeAt } from "../lib/scrub";

afterEach(cleanup);

beforeAll(() => {
  // jsdom has no PointerEvent: a MouseEvent with the pointer fields React reads.
  if (!("PointerEvent" in window)) {
    class PointerEventShim extends MouseEvent {
      pointerId: number;
      pointerType: string;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
        this.pointerType = init.pointerType ?? "mouse";
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PointerEventShim;
  }
});

describe("scrub math", () => {
  it("maps a pointer to the bar, clamped to its ends", () => {
    expect(scrubRatio(150, 100, 200)).toBe(0.25);
    expect(scrubRatio(50, 100, 200)).toBe(0);
    expect(scrubRatio(400, 100, 200)).toBe(1);
    expect(scrubRatio(150, 100, 0)).toBe(0);
    expect(scrubTimeAt(200, 100, 200, 60_000)).toBe(30_000);
    expect(scrubTimeAt(200, 100, 200, 0)).toBe(0);
  });

  it("moves 5 s per arrow, 30 s with Shift, a tenth per page, and to either end", () => {
    expect(scrubKeyTarget("ArrowRight", 10_000, 600_000)).toBe(15_000);
    expect(scrubKeyTarget("ArrowLeft", 10_000, 600_000)).toBe(5_000);
    expect(scrubKeyTarget("ArrowUp", 10_000, 600_000, true)).toBe(40_000);
    expect(scrubKeyTarget("ArrowDown", 3_000, 600_000)).toBe(0);
    expect(scrubKeyTarget("PageUp", 10_000, 600_000)).toBe(70_000);
    expect(scrubKeyTarget("PageDown", 10_000, 20_000)).toBe(5_000);
    expect(scrubKeyTarget("End", 10_000, 600_000)).toBe(600_000);
    expect(scrubKeyTarget("Home", 10_000, 600_000)).toBe(0);
    expect(scrubKeyTarget("ArrowRight", 598_000, 600_000)).toBe(600_000);
    expect(scrubKeyTarget("Enter", 10_000, 600_000)).toBeNull();
    expect(scrubKeyTarget("ArrowRight", 0, 0)).toBeNull();
  });

  it("ticks the marks inside the bar once each", () => {
    expect(markRatios([{ atMs: 0 }, { atMs: 25_000 }, { atMs: 25_000 }, { atMs: 50_000 }, { atMs: 100_000 }], 100_000)).toEqual([
      0.25, 0.5,
    ]);
    expect(markRatios([{ atMs: 5 }], 0)).toEqual([]);
  });

  it("formats times", () => {
    expect(clockLabel(65_000)).toBe("1:05");
    expect(clockLabel(3_725_000)).toBe("1:02:05");
    expect(clockLabel(-5)).toBe("0:00");
  });
});

function setup(props: Partial<Parameters<typeof Scrubber>[0]> = {}) {
  const onSeek = vi.fn();
  const onScrub = vi.fn();
  render(
    <Scrubber positionMs={20_000} durationMs={200_000} onSeek={onSeek} onScrub={onScrub} data-testid="scrub" {...props} />,
  );
  const bar = screen.getByTestId("scrub");
  // The bar spans x = 100…300.
  bar.getBoundingClientRect = () => ({ left: 100, width: 200, top: 0, height: 16, right: 300, bottom: 16, x: 100, y: 0, toJSON: () => ({}) });
  return { bar, onSeek, onScrub };
}

describe("Scrubber", () => {
  it("keeps the reported time but ignores taps and keys while a seek is pending", () => {
    const { bar, onSeek, onScrub } = setup({ disabled: true });
    expect(bar.getAttribute("aria-disabled")).toBe("true");
    expect(bar.getAttribute("aria-valuenow")).toBe("20");
    fireEvent.pointerDown(bar, { clientX: 200 });
    fireEvent.pointerUp(bar, { clientX: 200 });
    fireEvent.keyDown(bar, { key: "ArrowRight" });
    expect(onSeek).not.toHaveBeenCalled();
    expect(onScrub).not.toHaveBeenCalled();
  });

  it("drags with a finger: follows it, previews the time, and seeks once on release", () => {
    const { bar, onSeek, onScrub } = setup();
    fireEvent.pointerDown(bar, { clientX: 150, pointerType: "touch", pointerId: 3 });
    expect(onScrub).toHaveBeenLastCalledWith(50_000);
    fireEvent.pointerMove(bar, { clientX: 250, pointerType: "touch", pointerId: 3 });
    expect(onScrub).toHaveBeenLastCalledWith(150_000);
    expect(bar.getAttribute("data-dragging")).toBe("true");
    expect(bar.getAttribute("aria-valuenow")).toBe("150");
    expect(screen.getByTestId("scrub-preview").textContent).toBe("2:30");
    expect(onSeek).not.toHaveBeenCalled();
    fireEvent.pointerUp(bar, { clientX: 250, pointerType: "touch", pointerId: 3 });
    expect(onSeek).toHaveBeenCalledTimes(1);
    expect(onSeek).toHaveBeenCalledWith(150_000);
    expect(onScrub).toHaveBeenLastCalledWith(null);
    expect(bar.getAttribute("data-dragging")).toBe("false");
    expect(screen.queryByTestId("scrub-preview")).toBeNull();
  });

  it("jumps where it's tapped, and drags past the ends to the ends", () => {
    const { bar, onSeek } = setup();
    fireEvent.pointerDown(bar, { clientX: 200 });
    fireEvent.pointerUp(bar, { clientX: 200 });
    expect(onSeek).toHaveBeenLastCalledWith(100_000);
    fireEvent.pointerDown(bar, { clientX: 120 });
    fireEvent.pointerMove(bar, { clientX: 900 });
    fireEvent.pointerUp(bar, { clientX: 900 });
    expect(onSeek).toHaveBeenLastCalledWith(200_000);
  });

  it("doesn't seek when the drag is cancelled (the page took the gesture)", () => {
    const { bar, onSeek, onScrub } = setup();
    fireEvent.pointerDown(bar, { clientX: 150, pointerType: "touch" });
    fireEvent.pointerCancel(bar, { pointerType: "touch" });
    fireEvent.pointerUp(bar, { clientX: 150, pointerType: "touch" });
    expect(onSeek).not.toHaveBeenCalled();
    expect(onScrub).toHaveBeenLastCalledWith(null);
  });

  it("previews under a hovering mouse only, without seeking", () => {
    const { bar, onSeek } = setup({ renderPreview: (ms) => <span>frame {ms}</span> });
    fireEvent.pointerMove(bar, { clientX: 200, pointerType: "mouse" });
    expect(screen.getByTestId("scrub-preview").textContent).toBe("frame 100000");
    fireEvent.pointerLeave(bar, { pointerType: "mouse" });
    expect(screen.queryByTestId("scrub-preview")).toBeNull();
    fireEvent.pointerMove(bar, { clientX: 200, pointerType: "touch" });
    expect(screen.queryByTestId("scrub-preview")).toBeNull();
    expect(onSeek).not.toHaveBeenCalled();
  });

  it("seeks from the keyboard and describes itself to screen readers", () => {
    const { bar, onSeek } = setup();
    expect(bar.getAttribute("role")).toBe("slider");
    expect(bar.getAttribute("aria-valuetext")).toBe("0:20 of 3:20");
    fireEvent.keyDown(bar, { key: "ArrowRight" });
    expect(onSeek).toHaveBeenLastCalledWith(25_000);
    fireEvent.keyDown(bar, { key: "ArrowLeft", shiftKey: true });
    expect(onSeek).toHaveBeenLastCalledWith(0);
    fireEvent.keyDown(bar, { key: "End" });
    expect(onSeek).toHaveBeenLastCalledWith(200_000);
    fireEvent.keyDown(bar, { key: "a" });
    expect(onSeek).toHaveBeenCalledTimes(3);
  });

  it("ticks chapter starts and stays inert until the length is known", () => {
    setup({ marks: [{ atMs: 50_000 }, { atMs: 120_000 }] });
    expect(screen.getAllByTestId("scrub-mark")).toHaveLength(2);
    cleanup();
    const { bar, onSeek } = setup({ durationMs: 0 });
    fireEvent.pointerDown(bar, { clientX: 200 });
    fireEvent.pointerUp(bar, { clientX: 200 });
    fireEvent.keyDown(bar, { key: "ArrowRight" });
    expect(onSeek).not.toHaveBeenCalled();
    expect(bar.getAttribute("tabindex")).toBe("-1");
  });
});
