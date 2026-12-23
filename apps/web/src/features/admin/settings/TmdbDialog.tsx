import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button, Dialog, Field, Input, toast } from "@prism/ui";
import { queryKeys, useProviderSettings } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, RemoveDialog, useSubmit } from "../shared";

export function TmdbDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const configured = useProviderSettings().data?.tmdb_configured;
  const [key, setKey] = useState("");
  const [removing, setRemoving] = useState(false);
  const update = async (value: string) => {
    const settings = await prismClient.updateProviderSettings({ tmdb_configured: !!value, tmdb_api_key: value });
    qc.setQueryData(queryKeys.admin.providers(), settings);
    toast(value ? "TMDB key saved" : "TMDB key removed");
  };
  const { busy, error, submit } = useSubmit(async () => {
    if (!key.trim()) throw new Error("Enter a TMDB key or read access token.");
    await update(key.trim());
    onClose();
  });

  if (removing) {
    return (
      <RemoveDialog title="Remove TMDB key?" remove={() => update("")} onClose={onClose} testid="admin-tmdb-remove">
        <p>Existing titles and artwork stay in your library. New movie lookups will use file names.</p>
        <p>If the server sets PRISM_TMDB_API_KEY, restarting it restores that key.</p>
      </RemoveDialog>
    );
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title="TMDB API key"
      onSubmit={submit}
      error={error}
      footer={
        <>
          {configured && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="mr-auto text-danger"
              disabled={busy}
              onClick={() => setRemoving(true)}
              data-testid="admin-tmdb-remove"
            >
              Remove key
            </Button>
          )}
          <DialogFooter onClose={onClose} busy={busy} label="Save" testid="admin-tmdb-save" />
        </>
      }
    >
      <Field label="API key or read access token">
        <Input
          type="password"
          autoComplete="off"
          value={key}
          onChange={(e) => setKey(e.target.value)}
          required
          data-testid="admin-tmdb-input"
        />
      </Field>
    </Dialog>
  );
}
