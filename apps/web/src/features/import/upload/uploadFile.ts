import { PrismApiError, type CompleteUploadRequest, type IdentifyCandidateDto, type UploadSessionResponse, type UploadTargetDto } from "@prism/api-client";
import { encryptFilePartsWebCrypto } from "@prism/player";
import { prismClient } from "../../../lib/store";

function* rawParts(file: File, partSize: number, direct: boolean) {
  if (!Number.isSafeInteger(partSize) || partSize < 1) throw new Error("Invalid upload part size");
  if (direct && file.size === 0) yield file.slice();
  for (let offset = 0; offset < file.size; offset += partSize) {
    yield file.slice(offset, offset + partSize);
  }
}

type Failure = "reserve" | "send" | "finish" | "cancel" | "published";

export type TransferState =
  | { status: "uploading"; progressPct: number; cancel: () => void }
  | { status: "finishing" | "cancelling" }
  | { status: "error"; stage: Failure; message: string; retry: () => void; decline: () => void };

interface Transfer {
  file: File;
  relativePath: string;
  match: IdentifyCandidateDto | null;
  target: UploadTargetDto;
  signal: AbortSignal;
  report: (state: TransferState) => void;
}

function reserve({ file, relativePath, match, target, signal }: Transfer) {
  return prismClient.createUpload({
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
  }, signal);
}

function offerRetry({ signal, report }: Transfer, stage: Failure, error: unknown) {
  signal.throwIfAborted();
  const message = error instanceof Error ? error.message : "Upload failed";
  return new Promise<boolean>((resolve, reject) => {
    const stop = () => reject(signal.reason);
    signal.addEventListener("abort", stop, { once: true });
    const choose = (retry: boolean) => {
      signal.removeEventListener("abort", stop);
      resolve(retry);
    };
    report({ status: "error", stage, message, retry: () => choose(true), decline: () => choose(false) });
  });
}

async function cancelSession(transfer: Transfer, uploadId: string, finishing = false) {
  for (;;) {
    transfer.signal.throwIfAborted();
    transfer.report({ status: "cancelling" });
    try {
      await prismClient.cancelUpload(uploadId, transfer.signal);
      return "cancelled";
    } catch (error) {
      if (finishing && error instanceof PrismApiError && error.status === 409) {
        const retry = await offerRetry(transfer, "published", new Error("The file may already be saved. Retry to confirm it."));
        return retry ? "finish" : "dismissed";
      }
      if (!await offerRetry(transfer, "cancel", error)) return "dismissed";
    }
  }
}

async function sendParts(transfer: Transfer, session: UploadSessionResponse, controller: AbortController) {
  const { file, report } = transfer;
  const { signal } = controller;
  const total = session.encryption?.ciphertext_size_bytes ?? file.size;
  const parts = session.encryption
    ? encryptFilePartsWebCrypto(file, session.encryption, session.chunk_size_bytes)
    : rawParts(file, session.chunk_size_bytes, session.direct_s3_multipart);
  const receipts: NonNullable<CompleteUploadRequest["parts"]> = [];
  let sent = 0;
  let progressPct = 5;
  const showProgress = () => report({ status: "uploading", progressPct, cancel: () => controller.abort() });
  for await (const part of parts) {
    for (let resume = false; ; resume = true) {
      signal.throwIfAborted();
      try {
        if (session.direct_s3_multipart) {
          const partNumber = receipts.length + 1;
          const presign = await prismClient.presignUploadPart(session.upload_id, partNumber, signal);
          const response = await fetch(presign.url, { method: "PUT", body: part, signal });
          if (!response.ok) throw new Error(`Direct S3 part ${partNumber} failed (${response.status})`);
          const etag = response.headers.get("etag")?.replaceAll('"', "");
          if (!etag) throw new Error("Storage didn't return a receipt. Expose ETag in the bucket's CORS settings.");
          receipts.push({ part_number: partNumber, etag });
        } else {
          await prismClient.patchUploadChunk(session.upload_id, sent, part, { signal, resume });
        }
        break;
      } catch (error) {
        signal.throwIfAborted();
        if (!await offerRetry(transfer, "send", error)) controller.abort();
        signal.throwIfAborted();
        showProgress();
      }
    }
    signal.throwIfAborted();
    sent += part.size;
    const next = total === 0 ? 90 : 5 + Math.round(85 * sent / total);
    if (next > progressPct) {
      progressPct = next;
      showProgress();
    }
  }
  return receipts;
}

export async function uploadFile(transfer: Transfer): Promise<string | null> {
  const { signal, report } = transfer;
  const controller = new AbortController();
  const stop = () => controller.abort();
  signal.throwIfAborted();
  signal.addEventListener("abort", stop, { once: true });
  let session: UploadSessionResponse;
  let parts: CompleteUploadRequest["parts"];
  try {
    for (;;) {
      controller.signal.throwIfAborted();
      report({ status: "uploading", progressPct: 5, cancel: () => {
        report({ status: "cancelling" });
        stop();
      } });
      try {
        session = await reserve(transfer);
        break;
      } catch (error) {
        signal.throwIfAborted();
        if (controller.signal.aborted || !await offerRetry(transfer, "reserve", error)) return null;
      }
    }
    try {
      controller.signal.throwIfAborted();
      parts = await sendParts(transfer, session, controller);
      controller.signal.throwIfAborted();
    } catch (error) {
      signal.throwIfAborted();
      await cancelSession(transfer, session.upload_id);
      if (!controller.signal.aborted) throw error;
      return null;
    }
  } finally {
    signal.removeEventListener("abort", stop);
  }

  for (;;) {
    signal.throwIfAborted();
    report({ status: "finishing" });
    try {
      await prismClient.completeUpload(session.upload_id, { parts, expected_blake3: null }, signal);
      return session.relative_path;
    } catch (error) {
      if (await offerRetry(transfer, "finish", error)) continue;
      if (await cancelSession(transfer, session.upload_id, true) !== "finish") return null;
    }
  }
}
