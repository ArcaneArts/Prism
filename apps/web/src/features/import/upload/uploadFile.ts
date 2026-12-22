import type { IdentifyCandidateDto, UploadTargetDto } from "@prism/api-client";
import { encryptFilePartsWebCrypto } from "@prism/player";
import { prismClient } from "../../../lib/store";

function* rawParts(file: File, partSize: number, direct: boolean) {
  if (!Number.isSafeInteger(partSize) || partSize < 1) throw new Error("Invalid upload part size");
  if (direct && file.size === 0) yield file.slice();
  for (let offset = 0; offset < file.size; offset += partSize) {
    yield file.slice(offset, offset + partSize);
  }
}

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

  const total = sess.encryption?.ciphertext_size_bytes ?? file.size;
  const parts = sess.encryption
    ? encryptFilePartsWebCrypto(file, sess.encryption, sess.chunk_size_bytes)
    : rawParts(file, sess.chunk_size_bytes, sess.direct_s3_multipart);
  const receipts: { part_number: number; etag: string }[] = [];
  let sent = 0;
  let progress = 5;
  for await (const part of parts) {
    if (sess.direct_s3_multipart) {
      const partNumber = receipts.length + 1;
      const presign = await prismClient.presignUploadPart(sess.upload_id, partNumber);
      const res = await fetch(presign.url, { method: "PUT", body: part });
      if (!res.ok) throw new Error(`Direct S3 part ${partNumber} failed (${res.status})`);
      receipts.push({ part_number: partNumber, etag: (res.headers.get("etag") ?? "").replaceAll('"', "") });
    } else {
      await prismClient.patchUploadChunk(sess.upload_id, sent, part);
    }
    sent += part.size;
    const next = total === 0 ? 90 : 5 + Math.round(85 * sent / total);
    if (next > progress) onProgress(next);
    progress = next;
  }

  await prismClient.completeUpload(sess.upload_id, { parts: receipts, expected_blake3: null });
  onProgress(100);
  return sess.relative_path;
}
