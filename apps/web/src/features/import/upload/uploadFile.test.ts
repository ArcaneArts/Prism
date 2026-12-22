import { afterEach, expect, it, vi } from "vitest";
import type { UploadTargetDto } from "@prism/api-client";
import { prismClient } from "../../../lib/store";
import { uploadFile, type TransferState } from "./uploadFile";

vi.mock("../../../lib/store", () => ({ prismClient: {
  createUpload: vi.fn(), presignUploadPart: vi.fn(), patchUploadChunk: vi.fn(), completeUpload: vi.fn(), cancelUpload: vi.fn(),
} }));

const target: UploadTargetDto = {
  name: "Raw", source_id: "source", library_id: "library", driver_kind: "s3", encrypt_s3: false,
};

afterEach(() => {
  vi.resetAllMocks();
  vi.unstubAllGlobals();
});

function directUpload(size: number) {
  const file = new File([Uint8Array.from({ length: size }, (_value, index) => index)], "video.mp4");
  vi.mocked(prismClient.createUpload).mockResolvedValue({
    upload_id: "session", relative_path: "video (2).mp4", target_source_id: "source", chunk_size_bytes: 4,
    direct_s3_multipart: true, state: "pending", received_bytes: 0, expires_at: "later",
  });
  vi.mocked(prismClient.presignUploadPart).mockImplementation(async (_id, part) => ({
    part_number: part, url: `https://storage/${part}`, expires_at: "later",
  }));
  return {
    file, relativePath: file.name, match: null, target, signal: new AbortController().signal,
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

it("releases a paused upload on sign-out without acting as the next account", async () => {
  const transfer = directUpload(6);
  const lifetime = new AbortController();
  const send = vi.fn().mockRejectedValue(new TypeError("disconnected"));
  vi.stubGlobal("fetch", send);
  transfer.report.mockImplementation((state: TransferState) => {
    if (state.status !== "error") return;
    lifetime.abort();
    state.retry();
  });
  await expect(uploadFile({ ...transfer, signal: lifetime.signal })).rejects.toMatchObject({ name: "AbortError" });
  expect(send).toHaveBeenCalledTimes(1);
  expect(prismClient.cancelUpload).not.toHaveBeenCalled();
  expect(prismClient.completeUpload).not.toHaveBeenCalled();
});
