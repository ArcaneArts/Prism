import { afterEach, expect, it, vi } from "vitest";
import { deviceId, randomId } from "./ids";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const random = crypto.getRandomValues.bind(crypto);

function browser(saved: Record<string, string> = {}, writable = true) {
  const values = new Map(Object.entries(saved));
  vi.stubGlobal("crypto", { getRandomValues: random });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: vi.fn((key: string, value: string) => {
      if (!writable) throw new DOMException("full", "QuotaExceededError");
      values.set(key, value);
    }),
  });
  return values;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

it("makes valid ids where the page isn't secure", () => {
  browser();
  const ids = Array.from({ length: 50 }, randomId);
  for (const id of ids) expect(id).toMatch(UUID);
  expect(new Set(ids).size).toBe(50);
});

it("gives two browsers on a plain LAN address their own ids and keeps them", () => {
  browser();
  const first = deviceId("device");
  expect(first).toMatch(UUID);
  expect(deviceId("device")).toBe(first);
  browser();
  expect(deviceId("device")).not.toBe(first);
});

it("replaces the shared id once and leaves others alone", () => {
  const values = browser({ device: "this-device", tv: "tv-old" });
  const replaced = deviceId("device");
  expect(replaced).toMatch(UUID);
  expect(values.get("device")).toBe(replaced);
  expect(deviceId("device")).toBe(replaced);
  expect(deviceId("tv", "tv-")).toBe("tv-old");
  expect(localStorage.setItem).toHaveBeenCalledTimes(1);
});

it("keeps one id for the page when storage can't be written", () => {
  browser({}, false);
  const id = deviceId("private", "tv-");
  expect(id.slice(3)).toMatch(UUID);
  expect(deviceId("private", "tv-")).toBe(id);
});
