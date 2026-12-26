import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PrismApiError, type UploadSessionResponse, type UploadTargetDto } from "@prism/api-client";
import type { NativeUpload, NativeUploads } from "@prism/player";
import { prismClient } from "../../../lib/store";
import type { Pause } from "./filePool";
import { findHandedOver } from "./nativeUploads";
import { followUpload, uploadFile, type TransferState } from "./uploadFile";

vi.mock("../../../lib/store", () => ({
  prismClient: {
    createUpload: vi.fn(), presignUploadPart: vi.fn(), patchUploadChunk: vi.fn(), completeUpload: vi.fn(), cancelUpload: vi.fn(),
  },
  useAuthStore: { getState: () => ({ serverUrl: "http://worker", user: { id: "ana" } }) },
}));

const target: UploadTargetDto = {
  name: "Raw", source_id: "source", library_id: "library", driver_kind: "s3", encrypt_s3: false,
};

const paused = vi.fn();
const pause: Pause = (decision) => {
  paused();
  return decision;
};

beforeEach(() => {
  vi.stubGlobal("window", Object.assign(new EventTarget(), { setInterval, clearInterval }));
  vi.stubGlobal("document", Object.assign(new EventTarget(), { visibilityState: "visible" }));
});

afterEach(() => {
  vi.resetAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const session: UploadSessionResponse = {
  upload_id: "session", relative_path: "video (2).mp4", target_source_id: "source", chunk_size_bytes: 4,
  direct_s3_multipart: true, state: "pending", received_bytes: 0, expires_at: "later",
};

function directUpload(size: number) {
  const file = new File([Uint8Array.from({ length: size }, (_value, index) => index)], "video.mp4");
  vi.mocked(prismClient.createUpload).mockResolvedValue(session);
  vi.mocked(prismClient.presignUploadPart).mockImplementation(async (_id, part) => ({
    part_number: part, url: `https://storage/${part}`, expires_at: "later",
  }));
  return {
    file, relativePath: file.name, match: null, target, signal: new AbortController().signal,
    pause,
    report: vi.fn<(state: TransferState) => void>(),
  };
}

it.each([0, 8, 11])("sends %i raw bytes as file slices with exact S3 receipts", async size => {
  const transfer = directUpload(size);
  const { file } = transfer;
  const read = vi.spyOn(file, "arrayBuffer");
  const slice = vi.spyOn(file, "slice");
  const parts: Blob[] = [];
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    if (!(init.body instanceof Blob)) throw new Error("Expected a blob");
    parts.push(init.body);
    expect(url).toBe(`https://storage/${parts.length}`);
    expect(slice).toHaveBeenCalledTimes(parts.length);
    return new Response(null, { headers: { ETag: `"part-${parts.length}"` } });
  });
  await expect(uploadFile(transfer)).resolves.toBe("video (2).mp4");
  expect(read).not.toHaveBeenCalled();
  expect(parts.map(part => part.size)).toEqual(size === 0 ? [0] : size === 8 ? [4, 4] : [4, 4, 3]);
  expect(await new Blob(parts).arrayBuffer()).toEqual(await file.arrayBuffer());
  expect(prismClient.patchUploadChunk).not.toHaveBeenCalled();
  expect(prismClient.completeUpload).toHaveBeenCalledExactlyOnceWith("session", {
    parts: parts.map((_part, index) => ({ part_number: index + 1, etag: `part-${index + 1}` })),
    expected_blake3: null,
  }, transfer.signal);
  expect(transfer.report).toHaveBeenLastCalledWith({ status: "finishing" });
});

it("renews the signature and sends the identical part when the bucket hides ETag", async () => {
  const transfer = directUpload(6);
  const send = vi.fn<typeof fetch>()
    .mockResolvedValueOnce(new Response(null))
    .mockResolvedValueOnce(new Response(null, { headers: { ETag: '"one"' } }))
    .mockResolvedValueOnce(new Response(null, { headers: { ETag: '"two"' } }));
  vi.stubGlobal("fetch", send);
  transfer.report.mockImplementation((state: TransferState) => {
    if (state.status !== "error") return;
    expect(state.message).toContain("ETag");
    state.retry();
    state.retry();
  });
  await expect(uploadFile(transfer)).resolves.toBe("video (2).mp4");
  expect(send.mock.calls[0]?.[1]?.body).toBe(send.mock.calls[1]?.[1]?.body);
  expect(vi.mocked(prismClient.presignUploadPart).mock.calls.map(call => call[1])).toEqual([1, 1, 2]);
  expect(prismClient.completeUpload).toHaveBeenCalledExactlyOnceWith("session", {
    parts: [{ part_number: 1, etag: "one" }, { part_number: 2, etag: "two" }], expected_blake3: null,
  }, transfer.signal);
});

it("cancels a pending reservation as soon as the worker returns its id", async () => {
  const transfer = directUpload(6);
  const result = uploadFile(transfer);
  const state = transfer.report.mock.calls[0]?.[0];
  if (state?.status !== "uploading") throw new Error("Expected cancellation during reservation");
  state.cancel();
  await expect(result).resolves.toBeNull();
  expect(prismClient.cancelUpload).toHaveBeenCalledExactlyOnceWith("session", transfer.signal);
  expect(prismClient.presignUploadPart).not.toHaveBeenCalled();
  expect(prismClient.completeUpload).not.toHaveBeenCalled();
});

it.each(["error", "waiting"])("releases an upload in state %s on sign-out without acting as the next account", async (status) => {
  const transfer = directUpload(6);
  const lifetime = new AbortController();
  const send = status === "waiting"
    ? vi.fn().mockRejectedValue(new TypeError("disconnected"))
    : vi.fn().mockResolvedValue(new Response(null, { status: 404 }));
  vi.stubGlobal("fetch", send);
  transfer.report.mockImplementation((state: TransferState) => {
    if (state.status !== status) return;
    lifetime.abort();
    if (state.status === "error") state.retry();
  });
  await expect(uploadFile({ ...transfer, signal: lifetime.signal })).rejects.toMatchObject({ name: "AbortError" });
  expect(send).toHaveBeenCalledTimes(1);
  expect(prismClient.cancelUpload).not.toHaveBeenCalled();
  expect(prismClient.completeUpload).not.toHaveBeenCalled();
});

describe("when the connection comes and goes", () => {
  const statuses = (transfer: ReturnType<typeof directUpload>) => transfer.report.mock.calls.map(([state]) => state.status);
  const receipt = (etag: string) => new Response(null, { headers: { ETag: `"${etag}"` } });
  const offline = () => new TypeError("Failed to fetch");

  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("window", Object.assign(new EventTarget(), { setInterval, clearInterval }));
  });

  it("finishes by itself with fresh links and sends only the interrupted part again", async () => {
    const transfer = directUpload(11);
    const bodies: [string, unknown][] = [];
    const down = new Set(["2"]);
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      const part = url.slice(-1);
      bodies.push([part, init.body]);
      if (down.has(part)) throw offline();
      return receipt(part);
    });
    vi.mocked(prismClient.completeUpload)
      .mockRejectedValueOnce(new PrismApiError(503, "storage_unavailable", "MinIO is starting"))
      .mockResolvedValue({ upload_id: "session", source_object_id: "object", item_ids: [] });
    const result = uploadFile(transfer);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(transfer.report).toHaveBeenLastCalledWith(expect.objectContaining({ status: "waiting", stage: "send" }));
    const tries = bodies.length;
    expect(tries).toBeGreaterThan(5);
    expect(tries).toBeLessThan(9);
    down.clear();
    window.dispatchEvent(new Event("online"));
    await vi.advanceTimersByTimeAsync(0);
    expect(bodies.length).toBe(tries + 2);
    await vi.advanceTimersByTimeAsync(2_000);
    await expect(result).resolves.toBe("video (2).mp4");
    expect(bodies.filter(([part]) => part !== "2").map(([part]) => part)).toEqual(["1", "3"]);
    expect(new Set(bodies.filter(([part]) => part === "2").map(([, body]) => body)).size).toBe(1);
    expect(prismClient.presignUploadPart).toHaveBeenCalledTimes(bodies.length);
    expect(prismClient.completeUpload).toHaveBeenCalledTimes(2);
    expect(vi.mocked(prismClient.completeUpload).mock.lastCall?.[1].parts?.map(part => part.part_number)).toEqual([1, 2, 3]);
    expect(statuses(transfer)).not.toContain("error");
    expect(paused).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("reserves the same upload again when the reply got lost", async () => {
    const transfer = directUpload(0);
    vi.mocked(prismClient.createUpload).mockReset().mockRejectedValueOnce(offline())
      .mockRejectedValueOnce(new PrismApiError(502, "http_error", "Bad gateway")).mockResolvedValue(session);
    vi.mocked(prismClient.completeUpload).mockResolvedValue({ upload_id: "session", source_object_id: "object", item_ids: [] });
    vi.stubGlobal("fetch", async () => receipt("1"));
    const result = uploadFile(transfer);
    await vi.advanceTimersByTimeAsync(4_000);
    await expect(result).resolves.toBe("video (2).mp4");
    const ids = vi.mocked(prismClient.createUpload).mock.calls.map(([request]) => request.upload_id);
    expect(ids).toHaveLength(3);
    expect(new Set(ids).size).toBe(1);
    expect(ids[0]).toMatch(/^[0-9a-f-]{36}$/);
  });

  it("asks the worker for its offset before it repeats a chunk", async () => {
    const transfer = directUpload(8);
    vi.mocked(prismClient.createUpload).mockResolvedValue({ ...session, direct_s3_multipart: false });
    vi.mocked(prismClient.completeUpload).mockResolvedValue({ upload_id: "session", source_object_id: "object", item_ids: [] });
    vi.mocked(prismClient.patchUploadChunk).mockResolvedValueOnce({ offset: 4, etag: "" })
      .mockRejectedValueOnce(offline()).mockResolvedValue({ offset: 8, etag: "" });
    const result = uploadFile(transfer);
    await vi.advanceTimersByTimeAsync(2_000);
    await expect(result).resolves.toBe("video (2).mp4");
    expect(vi.mocked(prismClient.patchUploadChunk).mock.calls.map(([, offset, , options]) => [offset, options?.resume]))
      .toEqual([[0, false], [4, false], [4, true]]);
  });

  it("requests an expired link again at once, but asks the user when a fresh one is refused too", async () => {
    const transfer = directUpload(4);
    const send = vi.fn().mockResolvedValueOnce(new Response(null, { status: 403 })).mockResolvedValue(receipt("1"));
    vi.stubGlobal("fetch", send);
    vi.mocked(prismClient.completeUpload).mockResolvedValue({ upload_id: "session", source_object_id: "object", item_ids: [] });
    await expect(uploadFile(transfer)).resolves.toBe("video (2).mp4");
    expect(prismClient.presignUploadPart).toHaveBeenCalledTimes(2);
    expect(statuses(transfer)).not.toContain("waiting");

    const refused = directUpload(4);
    send.mockResolvedValue(new Response(null, { status: 403 }));
    refused.report.mockImplementation((state: TransferState) => {
      if (state.status === "error") state.decline();
    });
    await expect(uploadFile(refused)).resolves.toBeNull();
    expect(statuses(refused)).toEqual(["uploading", "error", "cancelling"]);
    expect(prismClient.cancelUpload).toHaveBeenCalledTimes(1);
  });

  it.each([
    [new PrismApiError(403, "forbidden", "forbidden: upload access was removed"), "removed"],
    [new PrismApiError(409, "conflict", "conflict: upload expired; start a new upload"), "expired"],
    [new PrismApiError(507, "storage_full", "write staging file: os error 28"), "Free some space"],
  ])("gives the slot back while the user decides about %s", async (error, text) => {
    const transfer = directUpload(4);
    vi.stubGlobal("fetch", async () => receipt("1"));
    vi.mocked(prismClient.completeUpload).mockResolvedValue({ upload_id: "session", source_object_id: "object", item_ids: [] });
    vi.mocked(prismClient.presignUploadPart).mockRejectedValueOnce(error);
    transfer.report.mockImplementation((state: TransferState) => {
      if (state.status !== "error") return;
      expect(state.message).toContain(text);
      expect(state.stage).toBe("send");
      state.retry();
    });
    await expect(uploadFile(transfer)).resolves.toBe("video (2).mp4");
    expect(paused).toHaveBeenCalledTimes(1);
    expect(statuses(transfer)).toEqual(["uploading", "error", "queued", "uploading", "uploading", "finishing"]);
  });

  it("stops for a file that changed on disk instead of waiting for the connection", async () => {
    const transfer = directUpload(8);
    vi.stubGlobal("fetch", async () => { throw offline(); });
    vi.spyOn(Blob.prototype, "arrayBuffer").mockRejectedValue(new DOMException("changed", "NotReadableError"));
    await expect(uploadFile(transfer)).rejects.toThrow("changed or can't be read");
    vi.mocked(Blob.prototype.arrayBuffer).mockRestore();
    expect(prismClient.cancelUpload).toHaveBeenCalledTimes(1);
    expect(statuses(transfer)).toEqual(["uploading", "cancelling"]);
  });

  it("cancels while it waits, and removes the unfinished upload once the worker is back", async () => {
    const transfer = directUpload(8);
    vi.stubGlobal("fetch", async () => { throw offline(); });
    vi.mocked(prismClient.cancelUpload).mockRejectedValueOnce(offline()).mockResolvedValue(undefined);
    let clicked = false;
    transfer.report.mockImplementation((state: TransferState) => {
      if (state.status !== "waiting" || clicked) return;
      clicked = true;
      state.cancel();
    });
    const result = uploadFile(transfer);
    await vi.advanceTimersByTimeAsync(2_000);
    await expect(result).resolves.toBeNull();
    expect(prismClient.cancelUpload).toHaveBeenCalledTimes(2);
    expect(prismClient.completeUpload).not.toHaveBeenCalled();
    expect(statuses(transfer)).not.toContain("error");
  });

  it("confirms a file that was already saved when the user cancels a lost completion", async () => {
    const transfer = directUpload(4);
    vi.stubGlobal("fetch", async () => receipt("1"));
    vi.mocked(prismClient.completeUpload).mockRejectedValueOnce(offline())
      .mockResolvedValue({ upload_id: "session", source_object_id: "object", item_ids: [] });
    vi.mocked(prismClient.cancelUpload).mockRejectedValue(new PrismApiError(409, "conflict", "already published"));
    transfer.report.mockImplementation((state: TransferState) => {
      if (state.status === "waiting") state.cancel();
      if (state.status === "error" && state.stage === "published") state.retry();
    });
    await expect(uploadFile(transfer)).resolves.toBe("video (2).mp4");
    expect(prismClient.cancelUpload).toHaveBeenCalledTimes(1);
    expect(prismClient.completeUpload).toHaveBeenCalledTimes(2);
  });
});

describe("in the phone app", () => {
  /** Stands in for the native outbox. */
  function phone() {
    const held = new Map<string, NativeUpload>();
    const listeners = new Set<(upload: NativeUpload) => void>();
    const change = (uploadId: string, next: Partial<NativeUpload>) => {
      const upload = { ...held.get(uploadId)!, ...next };
      held.set(uploadId, upload);
      listeners.forEach((listener) => listener(upload));
    };
    const uploads = {
      send: vi.fn<NativeUploads["send"]>(async (_owner, file, { uploadId, name }) => {
        held.set(uploadId, {
          uploadId, name, sizeBytes: file.size, sentBytes: 0, totalBytes: 100, finished: false, refusal: null, waiting: false,
        });
      }),
      list: vi.fn<NativeUploads["list"]>(async () => [...held.values()]),
      watch: (listener: (upload: NativeUpload) => void) => {
        listeners.add(listener);
        return () => { listeners.delete(listener); };
      },
      retry: vi.fn(async (uploadId: string) => change(uploadId, { refusal: null })),
      remove: vi.fn(async (uploadId: string) => { held.delete(uploadId); }),
    } satisfies NativeUploads;
    Object.assign(window, { __PRISM_PLATFORM__: { uploads } });
    return { uploads, held, listeners, change };
  }

  it("hands the file over, shows its progress and never sends a part itself", async () => {
    const transfer = directUpload(11);
    const { uploads, held, listeners, change } = phone();
    const saved = uploadFile(transfer);
    await vi.waitFor(() => expect(transfer.report).toHaveBeenLastCalledWith(expect.objectContaining({ progressPct: 5 })));
    await vi.waitFor(() => expect(listeners.size).toBe(1));
    expect(uploads.send.mock.calls[0]?.[0]).toEqual({ baseUrl: "http://worker", userId: "ana" });
    expect(uploads.send.mock.calls[0]?.[2]).toEqual({
      uploadId: "session", name: "video.mp4", partBytes: 4, directS3: true, encryption: null,
    });
    expect(paused).toHaveBeenCalledOnce();
    change("session", { sentBytes: 50 });
    expect(transfer.report).toHaveBeenLastCalledWith(expect.objectContaining({ status: "uploading", progressPct: 48 }));
    change("session", { waiting: true });
    expect(transfer.report).toHaveBeenLastCalledWith(expect.objectContaining({ status: "waiting" }));
    change("session", { waiting: false, refusal: "The destination is full." });
    const refused = transfer.report.mock.lastCall?.[0];
    if (refused?.status !== "error") throw new Error("expected a refusal");
    expect(refused.message).toBe("The destination is full.");
    refused.retry();
    expect(uploads.retry).toHaveBeenCalledExactlyOnceWith("session");
    change("session", { sentBytes: 100, finished: true });
    await expect(saved).resolves.toBe("video (2).mp4");
    expect(held.size + listeners.size).toBe(0);
    expect(prismClient.presignUploadPart).not.toHaveBeenCalled();
    expect(prismClient.completeUpload).not.toHaveBeenCalled();
  });

  it("sends the file from the page if the app can't take it", async () => {
    const transfer = directUpload(4);
    const { uploads } = phone();
    uploads.send.mockRejectedValue(new Error("no space"));
    vi.stubGlobal("fetch", async () => new Response(null, { headers: { ETag: '"one"' } }));
    await expect(uploadFile(transfer)).resolves.toBe("video (2).mp4");
    expect(prismClient.completeUpload).toHaveBeenCalledOnce();
  });

  it("cancels in the app and with the worker", async () => {
    const transfer = directUpload(4);
    const { held, listeners } = phone();
    const saved = uploadFile(transfer);
    await vi.waitFor(() => expect(listeners.size).toBe(1));
    await vi.waitFor(() => expect(transfer.report.mock.lastCall?.[0]).toHaveProperty("cancel"));
    const state = transfer.report.mock.lastCall?.[0];
    if (!state || !("cancel" in state)) throw new Error("expected a cancel button");
    state.cancel();
    await expect(saved).resolves.toBeNull();
    expect(held.size).toBe(0);
    expect(prismClient.cancelUpload).toHaveBeenCalledExactlyOnceWith("session", transfer.signal);
  });

  it("finds what it handed over once the app is opened again", async () => {
    const { held, change } = phone();
    held.set("old", {
      uploadId: "old", name: "Trip.mp4", sizeBytes: 9, sentBytes: 40, totalBytes: 100, finished: false, refusal: null, waiting: false,
    });
    const found = vi.fn<(upload: NativeUpload) => void>();
    const stop = findHandedOver(found);
    await vi.waitFor(() => expect(found).toHaveBeenCalledOnce());
    const report = vi.fn<(state: TransferState) => void>();
    const saved = followUpload({ signal: new AbortController().signal, pause, report }, "old");
    await vi.waitFor(() => expect(report).toHaveBeenLastCalledWith(expect.objectContaining({ progressPct: 39 })));
    change("old", { finished: true });
    await expect(saved).resolves.toBe(true);
    expect(held.size).toBe(0);
    expect(found).toHaveBeenCalledOnce();
    stop();
  });
});
