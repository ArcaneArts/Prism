import type { IdentifyCandidateDto, UploadTargetDto } from "@prism/api-client";
import { encryptAllWebCrypto } from "@prism/player";
import { prismClient } from "../../../lib/store";

/**
 * Uploads one file: creates the upload session (with the identification picked before upload),
 * encrypts in the browser when the source is encrypted, sends the parts straight to S3 when the
 * session allows it (otherwise through the worker), then completes it. Reports 5–100%.
 */
export async function uploadFile(
  file: File,
  relativePath: string,
  match: IdentifyCandidateDto | null,
  target: UploadTargetDto,
  onProgress: (pct: number) => void
): Promise<string> {
  const sess = await prismClient.createUpload({
    target_library_id: target.library_id,
    target_source_id: target.source_id,
    relative_path: relativePath,
    plaintext_size_bytes: file.size,
    chunk_size_bytes: null,
    conflict_policy: "rename",
    pre_identified: match
      ? {
          provider: match.provider,
          external_id: match.external_id,
          item_kind: match.item_kind,
          title: match.title,
          person: match.person ?? null,
          year: match.year,
          season_number: match.season_number,
          episode_number: match.episode_number,
        }
      : null,
  });

  const plainBytes = new Uint8Array(await file.arrayBuffer());
  const payload = sess.encryption
    ? await encryptAllWebCrypto(
        sess.encryption.file_key_b64,
        sess.encryption.file_salt_b64,
        sess.encryption.chunk_size_bytes,
        plainBytes
      )
    : plainBytes;
  onProgress(35);

  const receipts: { part_number: number; etag: string }[] = [];
  const partSize = Math.max(sess.chunk_size_bytes, 5 * 1024 * 1024);
  const totalParts = Math.max(1, Math.ceil(payload.length / partSize));
  for (let i = 0; i < totalParts; i++) {
    const start = i * partSize;
    const slice = payload.slice(start, Math.min(payload.length, start + partSize));
    const partNumber = i + 1;
    if (sess.direct_s3_multipart) {
      const presign = await prismClient.presignUploadPart(sess.upload_id, partNumber);
      const res = await fetch(presign.url, { method: "PUT", body: slice });
      if (!res.ok) throw new Error(`Direct S3 part ${partNumber} failed (${res.status})`);
      receipts.push({ part_number: partNumber, etag: (res.headers.get("etag") ?? "").replaceAll('"', "") });
    } else {
      const res = await prismClient.patchUploadChunk(sess.upload_id, start, slice);
      receipts.push({ part_number: partNumber, etag: res.etag });
    }
    onProgress(35 + Math.round(((i + 1) / totalParts) * 55));
  }

  await prismClient.completeUpload(sess.upload_id, { parts: receipts, expected_blake3: null });
  onProgress(100);
  return sess.relative_path;
}
