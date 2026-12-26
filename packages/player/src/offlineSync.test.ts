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

const planFor = (deviceId: string, files: PlannedFile[] = []): OfflinePlanResponse => ({
  device_id: deviceId,
  total_bytes: files.reduce((total, f) => total + f.size_bytes, 0),
  files: files.map((f) => ({ ...f, item_kind: "track", rule_id: "rule" })),
  generated_at: "2026-12-01T00:00:00Z",
  keys_policy: "playback_session_per_file",
  skipped: [],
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

  it("retries files with a different size and excludes failed repairs from the report", async () => {
    const vault = new FakeVault([
      { mediaFileId: "short", bytes: 10 },
      { mediaFileId: "long", bytes: 200 },
      { mediaFileId: "fine", bytes: 100 },
    ], new Set(["short"]));
    const result = await reconcile([file("short"), file("long"), file("fine")], vault);
    expect(vault.calls).toEqual(["download:short", "download:long"]);
    expect(result.held.map((e) => e.mediaFileId).sort()).toEqual(["fine", "long"]);
    expect(result.failed.map((e) => e.file.media_file_id)).toEqual(["short"]);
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
  it.each([
    ["another device", planFor("phone")],
    ["absent rows", { ...planFor("tablet"), files: undefined }],
    ["missing row", { ...planFor("tablet"), total_bytes: 100 }],
    ["invalid row", { ...planFor("tablet"), files: [null] }],
    ["same file twice", planFor("tablet", [file("a"), file("a")])],
    ["missing title", { ...planFor("tablet"), files: [{ ...file("a", 0), title: undefined }] }],
    ["blank file", planFor("tablet", [file(" ")])],
    ["blank item", planFor("tablet", [{ ...file("a"), item_id: "" }])],
    ["negative size", planFor("tablet", [file("a", -1), file("b", 5)])],
    ["fractional size", planFor("tablet", [file("a", 0.5), file("b", 0.5)])],
    ["unsafe total", planFor("tablet", [file("a", Number.MAX_SAFE_INTEGER), file("b", 1)])],
    ["over budget", { ...planFor("tablet", [file("a")]), budget_bytes: 99 }],
  ])("preserves downloads and reports on invalid plans with %s", async (_, plan) => {
    const vault = new FakeVault([{ mediaFileId: "saved", bytes: 10 }]);
    const reports: string[] = [];
    await expect(syncDevice({
      getOfflinePlan: async () => plan as OfflinePlanResponse,
      reportOfflineFiles: async (id) => reports.push(id),
    }, "tablet", vault)).rejects.toThrow(/invalid offline plan/i);
    expect(vault.calls).toEqual([]);
    expect(reports).toEqual([]);
  });

  it("allows multiple parts of one item and an exact budget", async () => {
    const plan = planFor("tablet", [file("a"), { ...file("b"), item_id: "item-a" }]);
    const vault = new FakeVault();
    await syncDevice({
      getOfflinePlan: async () => ({ ...plan, budget_bytes: 200 }),
      reportOfflineFiles: async () => {},
    }, "tablet", vault);
    expect(vault.calls).toEqual(["download:a", "download:b"]);
  });

  it("leaves the vault alone when a plan arrives after a profile change", async () => {
    const ctrl = new AbortController();
    const vault = new FakeVault([{ mediaFileId: "saved", bytes: 20 }]);
    const client = {
      getOfflinePlan: async () => {
        ctrl.abort();
        return planFor("tablet");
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
      getOfflinePlan: async () => planFor("tablet"),
      reportOfflineFiles: async () => { throw new Error("unexpected report"); },
    }, "tablet", vault, { signal: ctrl.signal });
    expect(result.cancelled).toBe(true);
    expect(vault.calls).toEqual(["remove:old"]);
  });

  it("fetches the plan, reconciles and reports the held files", async () => {
    const reports: unknown[] = [];
    const plan = planFor("laptop", [file("a", 10), file("b", 20)]);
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
  const decryption = (sourceObjectId: string) => ({ source_object_id: sourceObjectId, plaintext_size_bytes: 7 }) as unknown as S3DecryptionParamsDto;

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

  it.each(["download", "remove"])("ignores a late native %s after sign-out", async (action) => {
    const ctrl = new AbortController();
    let manifest = JSON.stringify([{ mediaFileId: "old", sourceObjectId: "saved", bytes: 7 }]);
    const signOut = () => {
      ctrl.abort();
      manifest = "next account";
    };
    const vault = platformVault({
      signal: ctrl.signal,
      manifestKey: "manifest",
      store: { getItem: () => manifest, setItem: (_key, value) => { manifest = value; } },
      openDownload: async () => ({ delivery: "s3_direct", stream_url: "object", decryption: decryption("id") }),
      downloadDecrypted: async () => { signOut(); return "late"; },
      removeCopy: async () => signOut(),
    });
    const pending = action === "download" ? vault.download(file("new", 7)) : vault.remove("old");
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
    expect(manifest).toBe("next account");
  });

  function setup(delivery = "s3_direct", copySizes?: (ids: string[]) => Promise<Record<string, number | null>>, keys = true) {
    const map = new Map<string, string>();
    const store = { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v) };
    const downloads: string[] = [];
    const removed: string[] = [];
    const vault = platformVault({
      manifestKey: "vault",
      copySizes,
      store,
      openDownload: async (request) => ({
        delivery,
        stream_url: `https://s3.example/${request.media_file_id}`,
        decryption: keys ? decryption(`obj-${request.media_file_id}`) : null,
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

  it("does not overwrite a copy when the authorized file changed since planning", async () => {
    const { vault, downloads } = setup();
    await expect(vault.download(file("a", 8))).rejects.toThrow(/size changed/);
    expect(downloads).toEqual([]);
  });

  it("keeps the manifest when sizes could not be checked", async () => {
    const { vault, downloads, removed, map } = setup("s3_direct", async () => ({}));
    const original = JSON.stringify([{ mediaFileId: "a", sourceObjectId: "obj-a", bytes: 7 }]);
    map.set("vault", original);
    await expect(reconcile([], vault)).rejects.toThrow(/check downloaded files/);
    expect(map.get("vault")).toBe(original);
    expect(downloads).toEqual([]);
    expect(removed).toEqual([]);
  });

  it("keeps a physical copy until its last reference leaves the plan", async () => {
    const { vault, removed, map } = setup();
    map.set("vault", JSON.stringify([
      { mediaFileId: "a", sourceObjectId: "shared", bytes: 100 },
      { mediaFileId: "b", sourceObjectId: "shared", bytes: 100 },
    ]));
    await reconcile([file("b")], vault);
    expect(removed).toEqual([]);
    await reconcile([], vault);
    expect(removed).toEqual(["shared"]);
  });

  it("takes any file that comes sealed with its key, and says so when an older worker sends none", async () => {
    const sealed = setup("worker_stream");
    expect((await reconcile([file("a", 7, false)], sealed.vault)).held).toEqual([{ mediaFileId: "a", bytes: 7 }]);
    const plain = setup("worker_stream", undefined, false);
    const result = await reconcile([file("a", 7, false)], plain.vault);
    expect(result.failed[0]?.error).toMatch(/Update the worker/);
    expect(await plain.vault.list()).toEqual([]);
  });
});
