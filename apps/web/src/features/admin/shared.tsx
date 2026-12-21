import { useState, type ReactNode } from "react";
import { RefreshCw } from "lucide-react";
import type { LibraryDto } from "@prism/api-client";
import { Button, Dialog, errorText, toast } from "@prism/ui";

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
}: {
  title: string;
  children: ReactNode;
  remove: () => Promise<void>;
  onClose: () => void;
  testid: string;
}) {
  const { busy, error, submit } = useSubmit(async () => {
    await remove();
    onClose();
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={title}
      onSubmit={submit}
      error={error}
      data-testid={`${testid}-dialog`}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" variant="destructive" disabled={busy} data-testid={`${testid}-confirm`}>
            {busy ? "Removing…" : "Remove"}
          </Button>
        </>
      }
    >
      <div className="space-y-2 text-sm text-muted-foreground">{children}</div>
    </Dialog>
  );
}

/** "3 items" / "1 item". */
export function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? "" : "s"}`;
}
