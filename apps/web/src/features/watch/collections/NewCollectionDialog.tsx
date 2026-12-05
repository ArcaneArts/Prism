import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { Button, Checkbox, Dialog, Field, Input, List, toast } from "@prism/ui";
import { openCollection } from "../../../lib/detailStore";
import { invalidateCollections, runAction } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";

/**
 * Names a new collection. From a title's page it starts with that title (`items`); from the
 * Collections tab, `choices` offers titles to start it with.
 */
export function NewCollectionDialog({
  items = [],
  choices = [],
  openAfter = true,
  onClose,
}: {
  items?: MediaItemSummaryDto[];
  choices?: MediaItemSummaryDto[];
  /** Opens the new collection's page once made. */
  openAfter?: boolean;
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title="New collection"
      error={error}
      errorTestId="collection-error"
      data-testid="new-collection-dialog"
      onSubmit={async () => {
        setBusy(true);
        await runAction(
          () => prismClient.createCollection({ name: name.trim(), overview: null, item_ids: [...items.map((i) => i.id), ...picked] }),
          {
            setError,
            onSuccess: async (made) => {
              await invalidateCollections(qc);
              onClose();
              if (items.length > 0) toast(`Added to ${made.collection.name}`);
              if (openAfter) openCollection(made.collection.id);
            },
          },
        );
        setBusy(false);
      }}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy || !name.trim()} data-testid="create-collection-btn">
            Create
          </Button>
        </>
      }
    >
      <Field label="Name">
        <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Weekend movies" data-testid="new-collection-name" />
      </Field>
      {items.length > 0 && (
        <p className="text-sm text-muted-foreground">
          Starts with {items.length === 1 ? items[0]!.title : `${items.length} titles`}.
        </p>
      )}
      {choices.length > 0 && (
        <div className="space-y-1.5">
          <span className="text-xs font-medium text-muted-foreground">Start with</span>
          <List className="max-h-64 overflow-y-auto">
            {choices.map((m) => (
              <div key={m.id} className="px-3 py-2">
                <Checkbox
                  className="w-full"
                  checked={picked.includes(m.id)}
                  onChange={(e) => setPicked((p) => (e.target.checked ? [...p, m.id] : p.filter((x) => x !== m.id)))}
                  data-testid={`new-collection-item-${m.title}`}
                  label={
                    <>
                      {m.title} {m.year && <span className="text-xs text-muted-foreground">({m.year})</span>}
                    </>
                  }
                />
              </div>
            ))}
          </List>
        </div>
      )}
    </Dialog>
  );
}
