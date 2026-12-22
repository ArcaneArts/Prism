import { useState, type ReactNode } from "react";
import { RefreshCw } from "lucide-react";
import { PrismApiError, type BlockingUpload, type LibraryDto } from "@prism/api-client";
import { Button, Dialog, errorText, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";

export type ContentType = LibraryDto["content_type"];

export const CONTENT_TYPES: { value: ContentType; label: string }[] = [
  { value: "mixed", label: "Mixed" },
  { value: "movies", label: "Movies" },
  { value: "tv", label: "TV shows" },
  { value: "music", label: "Music" },
  { value: "audiobooks", label: "Audiobooks" },
  { value: "podcasts", label: "Podcasts" },
  { value: "ebooks", label: "Books" },
];

/** Runs a dialog's save: shows the worker's error in the dialog instead of dropping it. */
export function useSubmit<Args extends unknown[]>(fn: (...args: Args) => Promise<void>) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async (...args: Args) => {
    setBusy(true);
    setError(null);
    try {
      await fn(...args);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, submit };
}

export function DialogFooter({ onClose, busy, label, testid }: { onClose: () => void; busy: boolean; label: string; testid?: string }) {
  return (
    <>
      <Button type="button" variant="ghost" size="sm" onClick={onClose}>
        Cancel
      </Button>
      <Button type="submit" size="sm" disabled={busy} data-testid={testid}>
        {busy ? "Saving…" : label}
      </Button>
    </>
  );
}

/** A row button whose action reports through a toast. */
export function RowAction({
  icon: Icon,
  label,
  run,
  testid,
}: {
  icon: typeof RefreshCw;
  label: string;
  run: () => Promise<string>;
  testid?: string;
}) {
  const [busy, setBusy] = useState(false);
  return (
    <Button
      size="sm"
      variant="outline"
      disabled={busy}
      data-testid={testid}
      onClick={async () => {
        setBusy(true);
        try {
          toast(await run());
        } catch (err) {
          toast(errorText(err), "error");
        } finally {
          setBusy(false);
        }
      }}
    >
      <Icon className={busy ? "h-3.5 w-3.5 animate-spin" : "h-3.5 w-3.5"} /> {label}
    </Button>
  );
}

export function baseName(path: string): string {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/);
  return parts[parts.length - 1] ?? "";
}

/** Confirms removing something; only the Remove button removes it. */
export function RemoveDialog({
  title,
  children,
  remove,
  onClose,
  testid,
  uploadTarget,
}: {
  title: string;
  children: ReactNode;
  remove: () => Promise<void>;
  onClose: () => void;
  testid: string;
  uploadTarget?: "account" | "source";
}) {
  const [blocker, setBlocker] = useState<{ upload: BlockingUpload; confirming: boolean } | null>(null);
  const { busy, error, submit } = useSubmit(async () => {
    try {
      await remove();
    } catch (err) {
      if (uploadTarget && err instanceof PrismApiError && err.blockingUpload) {
        setBlocker({ upload: err.blockingUpload, confirming: false });
        return;
      }
      setBlocker(null);
      throw err;
    }
    onClose();
  });
  if (blocker?.confirming) {
    return (
      <CancelUploadDialog
        upload={blocker.upload}
        onClose={onClose}
        onBack={() => setBlocker({ ...blocker, confirming: false })}
      />
    );
  }
  return (
    <Dialog
      key={blocker?.upload.upload_id}
      open
      onClose={onClose}
      title={title}
      onSubmit={submit}
      error={error}
      data-testid={`${testid}-dialog`}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            {blocker ? "Close" : "Cancel"}
          </Button>
          <Button type="submit" size="sm" variant="destructive" disabled={busy} data-testid={`${testid}-confirm`}>
            {busy ? "Removing…" : blocker ? "Retry removal" : "Remove"}
          </Button>
        </>
      }
    >
      <div className="space-y-2 text-sm text-muted-foreground">{children}</div>
      {blocker && (
        <div className="space-y-2 text-sm">
          <div role="alert" className="space-y-1">
            <p className="font-medium">An unfinished upload is blocking removal.</p>
            <UploadDetails upload={blocker.upload} />
            <p className="text-muted-foreground">
              Wait for it to finish or cancel it, then try again.
              {uploadTarget === "account" && " To revoke access now, disable the account."}
            </p>
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busy}
            data-autofocus
            onClick={() => setBlocker({ ...blocker, confirming: true })}
          >
            Cancel upload…
          </Button>
        </div>
      )}
    </Dialog>
  );
}

function UploadDetails({ upload }: { upload: BlockingUpload }) {
  const expires = new Date(upload.expires_at);
  return (
    <div className="[overflow-wrap:anywhere]">
      <p><bdi>{upload.relative_path}</bdi></p>
      <p className="text-xs text-muted-foreground">
        <bdi>{upload.username}</bdi> to <bdi>{upload.source_name}</bdi> · {" "}
        {expires.getTime() <= Date.now() ? "Expired" : `Expires ${expires.toLocaleString()}`}
      </p>
    </div>
  );
}

function CancelUploadDialog({ upload, onClose, onBack }: { upload: BlockingUpload; onClose: () => void; onBack: () => void }) {
  const [refused, setRefused] = useState(false);
  const { busy, error, submit } = useSubmit(async () => {
    try {
      await prismClient.cancelUpload(upload.upload_id);
    } catch (err) {
      if (err instanceof TypeError) throw new Error("Connection lost. Retry to confirm cancellation.");
      if (!(err instanceof PrismApiError)) throw err;
      if (err.status >= 500) throw new Error(`Couldn't confirm cancellation. Check storage access and retry. HTTP ${err.status}.`);
      if (err.status !== 409) throw err;
      setRefused(true);
      return;
    }
    onClose();
    toast("Upload canceled. The account and storage are unchanged.");
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={refused ? "Can't cancel this upload" : "Cancel this upload?"}
      error={error}
      data-testid="cancel-upload-dialog"
      footer={refused ? (
        <Button type="button" size="sm" onClick={onClose}>Done</Button>
      ) : (
        <>
          <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={onBack} data-autofocus>
            {error ? "Back" : "Keep upload"}
          </Button>
          <Button type="button" variant="destructive" size="sm" disabled={busy} onClick={() => void submit()}>
            {busy ? "Canceling…" : error ? "Retry cancellation" : "Cancel upload"}
          </Button>
        </>
      )}
    >
      <div className="space-y-2 text-sm">
        <UploadDetails upload={upload} />
        {refused ? (
          <p role="alert">
            The file may already be saved. Check the destination. If the upload is unfinished, ask the uploader to retry in
            Import or wait for cleanup after expiry.
          </p>
        ) : (
          <p className="text-muted-foreground">
            This discards the partial file. The uploader will have to start over. It won't remove the account or storage.
          </p>
        )}
      </div>
    </Dialog>
  );
}

/** "3 items" / "1 item". */
export function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? "" : "s"}`;
}
