import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Dialog, Field, Input, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

export function TmdbDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [key, setKey] = useState("");
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.updateProviderSettings({ tmdb_configured: true, tmdb_api_key: key.trim() });
    await qc.invalidateQueries({ queryKey: queryKeys.admin.providers() });
    toast("TMDB key saved");
    onClose();
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title="TMDB API key"
      onSubmit={submit}
      error={error}
      footer={<DialogFooter onClose={onClose} busy={busy} label="Save" testid="admin-tmdb-save" />}
    >
      <Field label="API key or read access token">
        <Input type="password" value={key} onChange={(e) => setKey(e.target.value)} required data-testid="admin-tmdb-input" />
      </Field>
    </Dialog>
  );
}
