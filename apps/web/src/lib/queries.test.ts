import { describe, expect, it, vi } from "vitest";
import * as ui from "@prism/ui";

vi.mock("./store", () => ({ prismClient: {} }));

import { joinPages, nextOffset, queryKeys, runAction } from "./queries";

describe("queryKeys", () => {
  it("produces stable hierarchical keys for cache invalidation", () => {
    expect(queryKeys.watchHome(null)).toEqual(["watch-home", null]);
    expect(queryKeys.watchHome("lib-1")).toEqual(["watch-home", "lib-1"]);
    expect(queryKeys.watchHomeAll()).toEqual(["watch-home"]);
    expect(queryKeys.admin.sources()).toEqual(["admin-sources"]);
    expect(queryKeys.playlist("p1")).toEqual(["playlist", "p1"]);
  });
});

describe("a list in pages", () => {
  const key = (row: { id: string }) => row.id;
  const rows = (...ids: string[]) => ids.map((id) => ({ id }));

  it("asks for the next page until a short one", () => {
    expect(nextOffset([rows("a", "b")], 2, key)).toBe(2);
    expect(nextOffset([rows("a", "b"), rows("c", "d")], 2, key)).toBe(4);
    expect(nextOffset([rows("a", "b"), rows("c")], 2, key)).toBeUndefined();
    expect(nextOffset([rows("a", "b"), []], 2, key)).toBeUndefined();
    expect(nextOffset([[]], 2, key)).toBeUndefined();
  });

  it("stops when a worker without paging sends the same rows again", () => {
    expect(nextOffset([rows("a", "b"), rows("a", "b")], 2, key)).toBeUndefined();
  });

  it("shows a title once when one added meanwhile pushed it onto the next page", () => {
    expect(joinPages([rows("a", "b"), rows("b", "c")], key)).toEqual(rows("a", "b", "c"));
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
