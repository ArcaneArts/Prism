import type { UploadSessionResponse } from "@prism/api-client";
import type { NativeUpload, NativeUploads, UploadOwner } from "@prism/player";
import { useAuthStore } from "../../../lib/store";

/** Uploads a row of this page already shows. */
const followed = new Set<string>();

function owner(): UploadOwner | null {
  const { serverUrl, user } = useAuthStore.getState();
  return user && { baseUrl: serverUrl || window.location.origin, userId: user.id };
}

function app(): NativeUploads | undefined {
  return window.__PRISM_PLATFORM__?.uploads;
}

/** Lets the phone app upload the file, so it goes on in the background. False if the page has to. */
export async function handOver(file: File, session: UploadSessionResponse): Promise<boolean> {
  const uploads = app();
  const who = owner();
  if (!uploads || !who) return false;
  followed.add(session.upload_id);
  try {
    await uploads.send(who, file, {
      uploadId: session.upload_id, name: file.name, partBytes: session.chunk_size_bytes,
      directS3: session.direct_s3_multipart, encryption: session.encryption ?? null,
    });
    return true;
  } catch {
    // No room for its copy of the file, or no session of its own yet.
    followed.delete(session.upload_id);
    await uploads.remove(session.upload_id).catch(() => undefined);
    return false;
  }
}

interface Follow {
  /** Ends with the login. The app goes on without the page. */
  signal: AbortSignal;
  /** Aborted once the user gives the upload up. */
  stop: AbortSignal;
  onChange: (upload: NativeUpload) => void;
}

/** Resolves once the app finished the upload (true), or the user gave it up (false). */
export async function follow(uploadId: string, { signal, stop, onChange }: Follow): Promise<boolean> {
  const uploads = app();
  const who = owner();
  if (!uploads || !who) return false;
  followed.add(uploadId);
  let end = () => {};
  try {
    const finished = await new Promise<boolean>((resolve, reject) => {
      const seen = (upload: NativeUpload | undefined) => {
        if (upload?.uploadId !== uploadId) return;
        if (upload.finished) resolve(true);
        else onChange(upload);
      };
      end = uploads.watch(seen);
      stop.addEventListener("abort", () => resolve(false), { once: true });
      signal.addEventListener("abort", () => reject(signal.reason), { once: true });
      // What happened before the first event.
      uploads.list(who).then((all) => seen(all.find((upload) => upload.uploadId === uploadId)), reject);
    });
    await uploads.remove(uploadId);
    return finished;
  } finally {
    end();
    followed.delete(uploadId);
  }
}

export function retryNative(uploadId: string): void {
  void app()?.retry(uploadId);
}

/** Reports uploads the app is still busy with, or finished while this page was closed. */
export function findHandedOver(onFound: (upload: NativeUpload) => void): () => void {
  const uploads = app();
  if (!uploads) return () => undefined;
  let active = true;
  const look = () => {
    const who = owner();
    if (who) void uploads.list(who).then((all) => {
      if (active) all.filter(({ uploadId }) => !followed.has(uploadId)).forEach(onFound);
    }, () => undefined);
  };
  look();
  // The app may not know this login yet, and says so by sending nothing.
  const end = uploads.watch(({ uploadId }) => {
    if (!followed.has(uploadId)) look();
  });
  return () => {
    active = false;
    end();
  };
}
