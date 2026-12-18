import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setAccentVars } from "./accentFade";
import { applyAccent } from "./navigation";

// A stand-in for the page: the root's inline style, its classes, and the frame clock.
let inline: Map<string, string>;
let classes: Set<string>;
let frames: Map<number, FrameRequestCallback>;
let nextFrame: number;
let now: number;
let reducedMotion: boolean;

function runFrame(at: number) {
  now = at;
  const due = [...frames.entries()];
  frames.clear();
  for (const [, cb] of due) cb(at);
}

beforeEach(() => {
  inline = new Map();
  classes = new Set();
  frames = new Map();
  nextFrame = 1;
  now = 1000;
  reducedMotion = false;
  const style = {
    getPropertyValue: (k: string) => inline.get(k) ?? "",
    setProperty: (k: string, v: string) => void inline.set(k, v),
    removeProperty: (k: string) => void inline.delete(k),
  };
  vi.stubGlobal("document", { documentElement: { style, classList: { contains: (c: string) => classes.has(c) } } });
  // The registered property's computed value: the inline value, or the default violet.
  vi.stubGlobal("getComputedStyle", () => ({
    getPropertyValue: (k: string) => inline.get(k) ?? (k === "--accent" ? "rgb(139, 92, 246)" : "rgb(255, 255, 255)"),
  }));
  vi.stubGlobal("window", { matchMedia: () => ({ matches: reducedMotion }) });
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    frames.set(nextFrame, cb);
    return nextFrame++;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => void frames.delete(id));
  vi.stubGlobal("performance", { now: () => now });
});

afterEach(() => {
  applyAccent(null);
  vi.unstubAllGlobals();
});

const RED = { color: "#e11d48", on: "#ffffff" };
const BLUE = { color: "#2563eb", on: "#000000" };

describe("applyAccent", () => {
  it("snaps outside a detail page", () => {
    applyAccent(RED);
    expect(inline.get("--accent")).toBe(RED.color);
    expect(inline.get("--accent-on")).toBe(RED.on);
    expect(frames.size).toBe(0);
  });

  it("crossfades frame by frame on a detail page, ending on the color itself", () => {
    applyAccent(RED);
    classes.add("prism-detail");
    applyAccent(BLUE);
    expect(inline.get("--accent")).toBe(RED.color);
    runFrame(1000 + 225);
    expect(inline.get("--accent")).toBe(`color-mix(in oklab, ${RED.color} 50%, ${BLUE.color})`);
    expect(inline.get("--accent-on")).toBe(`color-mix(in oklab, ${RED.on} 50%, ${BLUE.on})`);
    runFrame(1000 + 450);
    expect(inline.get("--accent")).toBe(BLUE.color);
    expect(inline.get("--accent-on")).toBe(BLUE.on);
    expect(frames.size).toBe(0);
  });

  it("keeps a fade going when the same accent is applied again", () => {
    applyAccent(RED);
    classes.add("prism-detail");
    applyAccent(BLUE);
    runFrame(1000 + 100);
    const mid = inline.get("--accent");
    applyAccent({ ...BLUE });
    expect(frames.size).toBe(1);
    expect(inline.get("--accent")).toBe(mid);
    runFrame(1000 + 450);
    expect(inline.get("--accent")).toBe(BLUE.color);
  });

  it("fades from where an interrupted fade had got to", () => {
    applyAccent(RED);
    classes.add("prism-detail");
    applyAccent(BLUE);
    runFrame(1000 + 225);
    // What the browser computes for the half-way mix (a plain color, not a nested mix).
    inline.set("--accent", "rgb(130, 40, 150)");
    applyAccent(RED);
    runFrame(1000 + 225 + 225);
    expect(inline.get("--accent")).toBe(`color-mix(in oklab, rgb(130, 40, 150) 50%, ${RED.color})`);
  });

  it("snaps with reduced motion", () => {
    applyAccent(RED);
    classes.add("prism-detail");
    reducedMotion = true;
    applyAccent(BLUE);
    expect(inline.get("--accent")).toBe(BLUE.color);
    expect(frames.size).toBe(0);
  });

  it("fades another element (the audio bar) on its own, whatever the page is", () => {
    const own = new Map<string, string>([["--accent", "#111111"], ["--accent-on", "#ffffff"]]);
    const bar = {
      style: {
        getPropertyValue: (k: string) => own.get(k) ?? "",
        setProperty: (k: string, v: string) => void own.set(k, v),
        removeProperty: (k: string) => void own.delete(k),
      },
    } as unknown as HTMLElement;
    vi.stubGlobal("getComputedStyle", (el: unknown) => ({
      getPropertyValue: (k: string) => (el === bar ? own.get(k) : inline.get(k)) ?? "",
    }));
    setAccentVars(bar, BLUE, true);
    expect(own.get("--accent")).toBe("#111111");
    runFrame(1000 + 225);
    expect(own.get("--accent")).toBe(`color-mix(in oklab, #111111 50%, ${BLUE.color})`);
    expect(inline.size).toBe(0);
    runFrame(1000 + 450);
    expect(own.get("--accent")).toBe(BLUE.color);
    expect(own.get("--accent-on")).toBe(BLUE.on);
  });

  it("sets the ring only for accents that have one, and clears everything with null", () => {
    applyAccent({ ...RED, ring: "gray" });
    expect(inline.get("--accent-ring")).toBe("gray");
    applyAccent(BLUE);
    expect(inline.has("--accent-ring")).toBe(false);
    applyAccent(null);
    expect(inline.size).toBe(0);
  });
});
