import type { LibraryDto } from "@prism/api-client";
import { Dialog } from "@prism/ui";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

/** Confirms re-identifying a library; hands the queued job back so the row can show progress. */
export function ReidentifyDialog({
  library,
  onStarted,
  onClose,
}: {
  library: LibraryDto;
  onStarted: (jobId: string) => void;
  onClose: () => void;
}) {
  const { busy, error, submit } = useSubmit(async () => {
    const { job_id } = await prismClient.reidentifyLibrary(library.id);
    onStarted(job_id);
    onClose();
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Re-identify ${library.name}?`}
      onSubmit={submit}
      error={error}
      footer={<DialogFooter onClose={onClose} busy={busy} label="Re-identify" testid="admin-reidentify-confirm" />}
      data-testid="admin-reidentify-dialog"
    >
      <p className="text-sm text-muted-foreground">
        Files identified automatically, or not at all, are matched again. Anything identified by hand stays as it is,
        and cloud-only files are not downloaded.
      </p>
    </Dialog>
  );
}
