import { useQueryClient } from "@tanstack/react-query";
import type { LibraryDto, StorageConnectionDto } from "@prism/api-client";
import { Dialog, errorText, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { DialogFooter } from "../shared";
import { StorageFields, addStorage, storageLabel, useStorageDraft } from "./storageForm";

/** The queries a new storage changes: the storage lists, the libraries and their counts. */
export const STORAGE_QUERIES = [
  queryKeys.admin.sources(),
  queryKeys.admin.connections(),
  queryKeys.libraries(),
  queryKeys.admin.libraryStats(),
];

/**
 * Adds storage to a library: a folder on the worker, or an S3 bucket (an existing connection's,
 * or new credentials entered here). The library files from it, scanning right away.
 */
export function AddStorageDialog({ library, conns, onClose }: { library: LibraryDto; conns: StorageConnectionDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [draft, setDraft] = useStorageDraft(conns);

  // Closes right away; the worker checks the folder in the background (a synced folder can take
  // a while to answer) and the result arrives as a toast.
  const submit = () => {
    const label = storageLabel(draft);
    onClose();
    toast(`Adding ${label}…`);
    addStorage(library, draft).then(
      async (created) => {
        await Promise.all(STORAGE_QUERIES.map((queryKey) => qc.invalidateQueries({ queryKey })));
        toast(`Added ${created.name}; scanning`);
      },
      (err: unknown) => toast(`Couldn't add ${label}: ${errorText(err)}`, "error"),
    );
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Add storage"
      dismissible={false}
      onSubmit={submit}
      footer={<DialogFooter onClose={onClose} busy={false} label="Add" testid="admin-source-submit" />}
      data-testid="admin-source-dialog"
    >
      <StorageFields draft={draft} onChange={setDraft} conns={conns} />
    </Dialog>
  );
}
