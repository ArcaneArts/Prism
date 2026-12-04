import { describe, expect, it, vi } from "vitest";
import * as ui from "@prism/ui";

vi.mock("./store", () => ({ prismClient: {} }));

import { queryKeys, runAction } from "./queries";

describe("queryKeys", () => {
  it("produces stable hierarchical keys for cache invalidation", () => {
    expect(queryKeys.watchHome(null)).toEqual(["watch-home", null]);
    expect(queryKeys.watchHome("lib-1")).toEqual(["watch-home", "lib-1"]);
    expect(queryKeys.watchHomeAll()).toEqual(["watch-home"]);
    expect(queryKeys.admin.sources()).toEqual(["admin-sources"]);
    expect(queryKeys.playlist("p1")).toEqual(["playlist", "p1"]);
  });
});

describe("runAction", () => {
  it("returns the value and emits an optional success toast", async () => {
    const spy = vi.spyOn(ui, "toast").mockImplementation(() => {});
    const res = await runAction(async () => 42, { successMessage: (n) => `Saved ${n}` });
    expect(res).toBe(42);
    expect(spy).toHaveBeenCalledWith("Saved 42");
    spy.mockRestore();
  });

  it("surfaces errors via toast(msg, 'error') when no dialog setError is provided", async () => {
    const spy = vi.spyOn(ui, "toast").mockImplementation(() => {});
    const res = await runAction(async () => {
      throw new Error("disk full");
    });
    expect(res).toBeUndefined();
    expect(spy).toHaveBeenCalledWith("disk full", "error");
    spy.mockRestore();
  });

  it("routes errors into dialog setError instead of toasting when provided", async () => {
    const toastSpy = vi.spyOn(ui, "toast").mockImplementation(() => {});
    const setError = vi.fn();
    await runAction(
      async () => {
        throw new Error("invalid path");
      },
      { setError }
    );
    expect(setError).toHaveBeenNthCalledWith(1, null);
    expect(setError).toHaveBeenNthCalledWith(2, "invalid path");
    expect(toastSpy).not.toHaveBeenCalled();
    toastSpy.mockRestore();
  });
});
