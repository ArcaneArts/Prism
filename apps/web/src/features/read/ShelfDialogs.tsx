import { useState } from "react";
import type { BookshelfDto } from "@prism/api-client";
import { Button, Dialog, Field, Input } from "@prism/ui";
import { queryKeys, runAction, useAppMutation } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { useRefreshShelves } from "./read";

/** Name a new shelf. A duplicate name comes back from the server as the dialog's error. */
export function NewShelfDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (shelf: BookshelfDto) => void }) {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const create = useAppMutation({
    mutationFn: (n: string) => prismClient.createBookshelf(n),
    invalidate: [queryKeys.bookshelves(), queryKeys.bookshelfAll()],
    onSuccess: onCreated,
    onError: setError,
  });
  const trimmed = name.trim();
  return (
    <Dialog
      open
      onClose={onClose}
      title="New shelf"
      onSubmit={() => {
        if (trimmed) create.mutate(trimmed);
      }}
      error={error}
      errorTestId="shelf-error"
      footer={
        <Button type="submit" size="sm" disabled={!trimmed || create.isPending} data-testid="create-shelf-btn">
          Create
        </Button>
      }
    >
      <Field label="Name">
        <Input value={name} onChange={(e) => setName(e.target.value)} data-testid="new-shelf-name" />
      </Field>
    </Dialog>
  );
}

/** Confirm deleting a shelf. The books stay in the library. */
export function DeleteShelfDialog({ shelf, onClose, onDeleted }: { shelf: BookshelfDto; onClose: () => void; onDeleted: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const refresh = useRefreshShelves();
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Delete ${shelf.name}?`}
      error={error}
      footer={
        <>
          <Button size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            size="sm"
            variant="destructive"
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              await runAction(() => prismClient.deleteBookshelf(shelf.id), {
                setError,
                onSuccess: () => {
                  refresh();
                  onDeleted();
                },
              });
              setBusy(false);
            }}
            data-testid="delete-shelf-confirm"
          >
            Delete shelf
          </Button>
        </>
      }
    >
      <p className="text-sm text-muted-foreground">The books stay in your library.</p>
    </Dialog>
  );
}
