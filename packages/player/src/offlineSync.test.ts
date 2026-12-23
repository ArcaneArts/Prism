import { describe, expect, it } from "vitest";
import type { OfflinePlanResponse, S3DecryptionParamsDto } from "@prism/api-client";
import {
  diffPlan,
  platformVault,
  reconcile,
  syncDevice,
  type OfflineVaultAdapter,
  type PlannedFile,
  type VaultEntry,
} from "./offlineSync";

const file = (id: string, bytes = 100, encrypted = true): PlannedFile => ({
  media_file_id: id,
  item_id: `item-${id}`,
  size_bytes: bytes,
  title: `Title ${id}`,
  encrypted,
});

/** An in-memory vault that records the order of calls and can fail chosen downloads. */
class FakeVault implements OfflineVaultAdapter {
  calls: string[] = [];
  constructor(
    public held: VaultEntry[] = [],
    private readonly failing = new Set<string>(),
  ) {}
  async list() {
    return [...this.held];
  }
  async download(f: PlannedFile) {
    this.calls.push(`download:${f.media_file_id}`);
    if (this.failing.has(f.media_file_id)) throw new Error("network went away");
    const entry = { mediaFileId: f.media_file_id, bytes: f.size_bytes };
    this.held.push(entry);
    return entry;
  }
  async remove(id: string) {
    this.calls.push(`remove:${id}`);
    this.held = this.held.filter((h) => h.mediaFileId !== id);
  }
}

describe("diffPlan", () => {
  it("downloads missing files once in plan order, removes unplanned ones, keeps the rest", () => {
    const diff = diffPlan([file("a"), file("b"), file("a"), file("c")], [
      { mediaFileId: "b", bytes: 100 },
      { mediaFileId: "z", bytes: 5 },
    ]);
    expect(diff.download.map((f) => f.media_file_id)).toEqual(["a", "c"]);
    expect(diff.remove).toEqual([{ mediaFileId: "z", bytes: 5 }]);
    expect(diff.keep).toEqual([{ mediaFileId: "b", bytes: 100 }]);
  });
});

describe("reconcile", () => {
  it("removes before downloading, carries on past a failure and reports what it holds", async () => {
    const vault = new FakeVault([{ mediaFileId: "old", bytes: 900 }, { mediaFileId: "b", bytes: 100 }], new Set(["c"]));
    const phases: string[] = [];
    const result = await reconcile([file("a"), file("b"), file("c"), file("d")], vault, {
      onProgress: (p) => phases.push(p.phase),
    });
    expect(vault.calls).toEqual(["remove:old", "download:a", "download:c", "download:d"]);
    expect(result.removed).toEqual(["old"]);
    expect(result.downloaded.map((d) => d.mediaFileId)).toEqual(["a", "d"]);
    expect(result.failed).toEqual([{ file: file("c"), error: "network went away" }]);
    expect(result.held.map((h) => h.mediaFileId).sort()).toEqual(["a", "b", "d"]);
    expect(phases[0]).toBe("removing");
    expect(phases.at(-1)).toBe("done");
  });

  it("does nothing when the vault already matches", async () => {
    const vault = new FakeVault([{ mediaFileId: "a", bytes: 100 }]);
    const result = await reconcile([file("a")], vault);
    expect(vault.calls).toEqual([]);
    expect(result.held).toEqual([{ mediaFileId: "a", bytes: 100 }]);
  });

  it("empties the vault for an empty plan", async () => {
    const vault = new FakeVault([{ mediaFileId: "a", bytes: 1 }, { mediaFileId: "b", bytes: 2 }]);
    const result = await reconcile([], vault);
    expect(result.removed).toEqual(["a", "b"]);
    expect(vault.held).toEqual([]);
  });

  it("stops when cancelled", async () => {
    const ctrl = new AbortController();
    const vault = new FakeVault();
    const original = vault.download.bind(vault);
    vault.download = async (f) => {
      const e = await original(f);
      ctrl.abort();
      return e;
    };
    const result = await reconcile([file("a"), file("b")], vault, { signal: ctrl.signal });
    expect(result.cancelled).toBe(true);
    expect(vault.calls).toEqual(["download:a"]);
    expect(result.held.map((h) => h.mediaFileId)).toEqual(["a"]);
  });
});

describe("syncDevice", () => {
  it("leaves the vault alone when a plan arrives after a profile change", async () => {
    const ctrl = new AbortController();
    const vault = new FakeVault([{ mediaFileId: "saved", bytes: 20 }]);
    const client = {
      getOfflinePlan: async () => {
        ctrl.abort();
        return { files: [] } as unknown as OfflinePlanResponse;
      },
      reportOfflineFiles: async () => { throw new Error("unexpected report"); },
    };
    await expect(syncDevice(client, "tablet", vault, { signal: ctrl.signal })).rejects.toMatchObject({ name: "AbortError" });
    expect(vault.calls).toEqual([]);
  });

  it("doesn't report under a different profile when cancellation happens during the last write", async () => {
    const ctrl = new AbortController();
    const vault = new FakeVault([{ mediaFileId: "old", bytes: 10 }]);
    const remove = vault.remove.bind(vault);
    vault.remove = async (id) => {
      await remove(id);
      ctrl.abort();
    };
    const result = await syncDevice({
      getOfflinePlan: async () => ({ files: [] } as unknown as OfflinePlanResponse),
      reportOfflineFiles: async () => { throw new Error("unexpected report"); },
    }, "tablet", vault, { signal: ctrl.signal });
    expect(result.cancelled).toBe(true);
    expect(vault.calls).toEqual(["remove:old"]);
  });

  it("fetches the plan, reconciles and reports the held files", async () => {
    const reports: unknown[] = [];
    const plan = { files: [file("a", 10), file("b", 20)] } as unknown as OfflinePlanResponse;
    const client = {
      getOfflinePlan: async (id: string) => {
        expect(id).toBe("laptop");
        return plan;
      },
      reportOfflineFiles: async (id: string, files: unknown) => {
        reports.push({ id, files });
      },
    };
    const vault = new FakeVault([{ mediaFileId: "gone", bytes: 3 }]);
    await syncDevice(client, "laptop", vault);
    expect(reports).toEqual([
      { id: "laptop", files: [{ media_file_id: "a", size_bytes: 10 }, { media_file_id: "b", size_bytes: 20 }] },
    ]);
  });
});

describe("platformVault", () => {
  const decryption = (sourceObjectId: string) => ({ source_object_id: sourceObjectId }) as unknown as S3DecryptionParamsDto;

  it("discards download authorization received after leaving the profile", async () => {
    const ctrl = new AbortController();
    const vault = platformVault({
      signal: ctrl.signal,
      manifestKey: "manifest",
      store: { getItem: () => null, setItem: () => { throw new Error("unexpected manifest change"); } },
      openDownload: async () => {
        ctrl.abort();
        return { delivery: "s3_direct", stream_url: "object", decryption: decryption("id") };
      },
      downloadDecrypted: async () => { throw new Error("unexpected download"); },
      removeCopy: async () => { throw new Error("unexpected removal"); },
    });
    await expect(vault.download(file("old"))).rejects.toMatchObject({ name: "AbortError" });
  });

  function setup(delivery = "s3_direct") {
    const map = new Map<string, string>();
    const store = { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v) };
    const downloads: string[] = [];
    const removed: string[] = [];
    const vault = platformVault({
      manifestKey: "vault",
      store,
      openDownload: async (request) => ({
        delivery,
        stream_url: `https://s3.example/${request.media_file_id}`,
        decryption: delivery === "s3_direct" ? decryption(`obj-${request.media_file_id}`) : null,
      }),
      downloadDecrypted: async (url, d) => {
        downloads.push(`${url}|${d.source_object_id}`);
        return `/vault/${d.source_object_id}.bin`;
      },
      removeCopy: async (id) => void removed.push(id),
    });
    return { vault, downloads, removed, map };
  }

  it("requests each download, remembers the cache entry and removes it by source object", async () => {
    const { vault, downloads, removed, map } = setup();
    await reconcile([file("a", 7)], vault);
    expect(downloads).toEqual(["https://s3.example/a|obj-a"]);
    expect(await vault.list()).toEqual([{ mediaFileId: "a", bytes: 7 }]);
    expect(JSON.parse(map.get("vault") ?? "[]")).toEqual([{ mediaFileId: "a", sourceObjectId: "obj-a", bytes: 7 }]);
    await reconcile([], vault);
    expect(removed).toEqual(["obj-a"]);
    expect(await vault.list()).toEqual([]);
  });

  it("fails a file that isn't on encrypted S3 with the reason", async () => {
    const { vault } = setup("worker_stream");
    const result = await reconcile([file("a", 7, false)], vault);
    expect(result.failed[0]?.error).toMatch(/isn't on encrypted S3/);
    expect(await vault.list()).toEqual([]);
  });
});
