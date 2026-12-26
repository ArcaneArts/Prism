import { PrismApiError, type CompleteUploadRequest, type IdentifyCandidateDto, type UploadSessionResponse, type UploadTargetDto } from "@prism/api-client";
import { encryptFilePartsWebCrypto } from "@prism/player";
import { randomId } from "../../../lib/ids";
import { prismClient } from "../../../lib/store";
import type { Pause } from "./filePool";
import { follow, handOver, retryNative } from "./nativeUploads";
import { retryPolicy, waitToRetry } from "./reconnect";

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
  /** `waiting` retries by itself. `queued` got its Retry and needs a free slot. */
  | { status: "waiting" | "queued"; stage: Failure; cancel: () => void }
  | { status: "finishing" | "cancelling" }
  | { status: "error"; stage: Failure; message: string; retry: () => void; decline: () => void };

interface Row {
  signal: AbortSignal;
  pause: Pause;
  report: (state: TransferState) => void;
}

interface Transfer extends Row {
  file: File;
  relativePath: string;
  match: IdentifyCandidateDto | null;
  target: UploadTargetDto;
}

function reserve({ file, relativePath, match, target, signal }: Transfer, uploadId: string) {
  return prismClient.createUpload({
    // A repeated request gets the same session back if only its reply was lost.
    upload_id: uploadId,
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

/** The browser refuses to read a selected file once it was changed, moved or deleted. */
function isUnreadable(error: unknown): boolean {
  return error instanceof DOMException && (error.name === "NotReadableError" || error.name === "NotFoundError");
}

function refusalText(error: unknown): string {
  if (error instanceof PrismApiError && error.status === 507) return "The destination is full. Free some space, then retry.";
  return error instanceof Error ? error.message : "Upload failed";
}

interface Step {
  stage: Failure;
  /** Aborted once the user gives this step up. */
  stop: AbortController;
  /** Reports the step as running again after a wait or a retry. */
  show: () => void;
}

/** Asks what to do about a refusal. The file's slot is free for another file until the user retries. */
async function offerRetry({ signal, pause, report }: Row, { stage, stop, show }: Step, error: unknown) {
  signal.throwIfAborted();
  const decision = new Promise<boolean>((resolve, reject) => {
    const end = () => reject(signal.reason);
    signal.addEventListener("abort", end, { once: true });
    const choose = (retry: boolean) => {
      signal.removeEventListener("abort", end);
      if (retry) report({ status: "queued", stage, cancel: () => stop.abort() });
      else stop.abort();
      resolve(retry);
    };
    report({ status: "error", stage, message: refusalText(error), retry: () => choose(true), decline: () => choose(false) });
  });
  await pause(decision, stop.signal);
  signal.throwIfAborted();
  if (!stop.signal.aborted) show();
}

/**
 * Repeats a request on its own while the connection, the worker or the storage is away, and asks
 * the user about a refusal. Resolves to null once the user gave the step up.
 */
async function persist<Result>(transfer: Row, step: Step, request: (again: boolean) => Promise<Result>) {
  const { signal, report } = transfer;
  const { stage, stop, show } = step;
  const retries = retryPolicy();
  let waited = false;
  for (let again = false; !stop.signal.aborted; again = true) {
    signal.throwIfAborted();
    try {
      const result = await request(again);
      if (waited) show();
      return result;
    } catch (error) {
      signal.throwIfAborted();
      if (stop.signal.aborted) break;
      if (isUnreadable(error)) throw error;
      const delay = retries.delayAfter(error);
      waited = delay !== null;
      if (delay === null) {
        await offerRetry(transfer, step, error);
        continue;
      }
      report({ status: "waiting", stage, cancel: () => {
        report({ status: "cancelling" });
        stop.abort();
      } });
      if (await waitToRetry(delay, [signal, stop.signal])) retries.restart();
    }
  }
  signal.throwIfAborted();
  return null;
}

async function cancelSession(transfer: Row, uploadId: string, finishing = false) {
  const show = () => transfer.report({ status: "cancelling" });
  show();
  const cancelled = await persist(transfer, { stage: "cancel", stop: new AbortController(), show }, async () => {
    try {
      await prismClient.cancelUpload(uploadId, transfer.signal);
      return true;
    } catch (error) {
      if (finishing && error instanceof PrismApiError && error.status === 409) return false;
      throw error;
    }
  });
  if (cancelled !== false) return "closed";
  const step: Step = { stage: "published", stop: new AbortController(), show };
  await offerRetry(transfer, step, new Error("The file may already be saved. Retry to confirm it."));
  return step.stop.signal.aborted ? "closed" : "finish";
}

async function sendPart(session: UploadSessionResponse, partNumber: number, part: Blob, signal: AbortSignal) {
  const put = async () => {
    const { url } = await prismClient.presignUploadPart(session.upload_id, partNumber, signal);
    return fetch(url, { method: "PUT", body: part, signal });
  };
  let response = await put();
  // A link can run out before it is used, for example while a laptop sleeps.
  if (response.status === 403) response = await put();
  if (!response.ok) {
    // S3 answers a body that stalled halfway with 400.
    const stalled = response.status === 400 && (await response.text()).includes("RequestTimeout");
    throw new PrismApiError(stalled ? 408 : response.status, "storage_error",
      `Direct S3 part ${partNumber} failed (${response.status})`);
  }
  const etag = response.headers.get("etag")?.replaceAll('"', "");
  if (!etag) throw new Error("Storage didn't return a receipt. Expose ETag in the bucket's CORS settings.");
  return { part_number: partNumber, etag };
}

async function sendParts(transfer: Transfer, session: UploadSessionResponse, stop: AbortController) {
  const { file, report } = transfer;
  const { signal } = stop;
  const total = session.encryption?.ciphertext_size_bytes ?? file.size;
  const parts = session.encryption
    ? encryptFilePartsWebCrypto(file, session.encryption, session.chunk_size_bytes)
    : rawParts(file, session.chunk_size_bytes, session.direct_s3_multipart);
  const receipts: NonNullable<CompleteUploadRequest["parts"]> = [];
  let sent = 0;
  let progressPct = 5;
  const show = () => report({ status: "uploading", progressPct, cancel: () => stop.abort() });
  for await (const part of parts) {
    await persist(transfer, { stage: "send", stop, show }, async (again) => {
      try {
        if (session.direct_s3_multipart) receipts.push(await sendPart(session, receipts.length + 1, part, signal));
        else await prismClient.patchUploadChunk(session.upload_id, sent, part, { signal, resume: again });
      } catch (error) {
        // An unreadable file fails like a lost connection. Reading it again tells them apart.
        if (error instanceof TypeError) await part.slice(0, 1).arrayBuffer();
        throw error;
      }
    });
    signal.throwIfAborted();
    sent += part.size;
    const next = percent(sent, total);
    if (next > progressPct) {
      progressPct = next;
      show();
    }
  }
  return receipts;
}

const percent = (sent: number, total: number) => 5 + Math.round(total === 0 ? 85 : 85 * sent / total);

/** Shows an upload the phone app is sending, until it is saved (true) or cancelled (false). */
export async function followUpload(row: Row, uploadId: string, stop = new AbortController()): Promise<boolean> {
  const cancel = () => stop.abort();
  const uploading = (progressPct: number) => row.report({ status: "uploading", progressPct, cancel });
  // The next file can have this one's slot. The app sends them one after the other.
  const saved = await row.pause(follow(uploadId, {
    signal: row.signal, stop: stop.signal,
    onChange({ sentBytes, totalBytes, refusal, waiting }) {
      const progressPct = percent(sentBytes, totalBytes);
      if (refusal) {
        row.report({ status: "error", stage: "send", message: refusal, decline: cancel, retry: () => {
          uploading(progressPct);
          retryNative(uploadId);
        } });
      } else if (waiting) row.report({ status: "waiting", stage: "send", cancel });
      else uploading(progressPct);
    },
  }), stop.signal);
  if (saved) return true;
  // It may have been saved just before.
  while (await cancelSession(row, uploadId, true) === "finish") {
    const finished = await persist(row, { stage: "finish", stop: new AbortController(), show: () => row.report({ status: "finishing" }) },
      () => prismClient.completeUpload(uploadId, { parts: [], expected_blake3: null }, row.signal));
    if (finished !== null) return true;
  }
  return false;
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
    const show = () => report({ status: "uploading", progressPct: 5, cancel: () => {
      report({ status: "cancelling" });
      stop();
    } });
    show();
    const uploadId = randomId();
    const reserved = await persist(transfer, { stage: "reserve", stop: controller, show }, () => reserve(transfer, uploadId));
    if (reserved === null) return null;
    session = reserved;
    if (await handOver(transfer.file, session)) {
      return await followUpload(transfer, session.upload_id, controller) ? session.relative_path : null;
    }
    try {
      controller.signal.throwIfAborted();
      parts = await sendParts(transfer, session, controller);
      controller.signal.throwIfAborted();
    } catch (error) {
      signal.throwIfAborted();
      const cancelled = controller.signal.aborted;
      await cancelSession(transfer, session.upload_id);
      if (cancelled) return null;
      throw isUnreadable(error) ? new Error("This file changed or can't be read anymore. Add it again.") : error;
    }
  } finally {
    signal.removeEventListener("abort", stop);
  }

  const show = () => report({ status: "finishing" });
  do {
    show();
    const saved = await persist(transfer, { stage: "finish", stop: new AbortController(), show }, () =>
      prismClient.completeUpload(session.upload_id, { parts, expected_blake3: null }, signal));
    if (saved !== null) return session.relative_path;
  } while (await cancelSession(transfer, session.upload_id, true) === "finish");
  return null;
}
