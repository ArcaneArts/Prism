import { afterEach, expect, it, vi } from "vitest";
import type { UploadTargetDto } from "@prism/api-client";
import { prismClient } from "../../../lib/store";
import { uploadFile } from "./uploadFile";

vi.mock("../../../lib/store", () => ({ prismClient: {
  createUpload: vi.fn(), presignUploadPart: vi.fn(), patchUploadChunk: vi.fn(), completeUpload: vi.fn(),
} }));

const target: UploadTargetDto = {
  name: "Raw", source_id: "source", library_id: "library", driver_kind: "s3", encrypt_s3: false,
};

afterEach(() => {
  vi.resetAllMocks();
  vi.unstubAllGlobals();
});

it.each([0, 8, 11])("sends %i raw bytes as file slices with exact S3 receipts", async size => {
  const file = new File([Uint8Array.from({ length: size }, (_value, index) => index)], "video.mp4");
  const read = vi.spyOn(file, "arrayBuffer");
  const slice = vi.spyOn(file, "slice");
  const progress = vi.fn();
  vi.mocked(prismClient.createUpload).mockResolvedValue({
    upload_id: "session", relative_path: "video (2).mp4", target_source_id: "source", chunk_size_bytes: 4,
    direct_s3_multipart: true, state: "pending", received_bytes: 0, expires_at: "later",
  });
  vi.mocked(prismClient.presignUploadPart).mockImplementation(async (_id, part) => ({
    part_number: part, url: `https://storage/${part}`, expires_at: "later",
  }));
  const parts: Blob[] = [];
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    if (!(init.body instanceof Blob)) throw new Error("Expected a blob");
    parts.push(init.body);
    expect(url).toBe(`https://storage/${parts.length}`);
    expect(slice).toHaveBeenCalledTimes(parts.length);
    return new Response(null, { headers: { ETag: `"part-${parts.length}"` } });
  });
  await expect(uploadFile(file, file.name, null, target, progress)).resolves.toBe("video (2).mp4");
  expect(read).not.toHaveBeenCalled();
  expect(parts.map(part => part.size)).toEqual(size === 0 ? [0] : size === 8 ? [4, 4] : [4, 4, 3]);
  expect(await new Blob(parts).arrayBuffer()).toEqual(await file.arrayBuffer());
  expect(prismClient.patchUploadChunk).not.toHaveBeenCalled();
  expect(prismClient.completeUpload).toHaveBeenCalledExactlyOnceWith("session", {
    parts: parts.map((_part, index) => ({ part_number: index + 1, etag: `part-${index + 1}` })),
    expected_blake3: null,
  });
  expect(progress).toHaveBeenLastCalledWith(100);
});
