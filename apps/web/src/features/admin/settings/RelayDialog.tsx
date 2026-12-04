import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Dialog, Field, Input, Switch, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

export function RelayDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const current = qc.getQueryData<{ enabled: boolean; relay_url?: string | null }>(queryKeys.admin.relay());
  const [url, setUrl] = useState(current?.relay_url ?? "");
  const [secret, setSecret] = useState("");
  const [enabled, setEnabled] = useState(current?.enabled ?? true);
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.updateRelaySettings({
      enabled,
      relay_url: url.trim() || null,
      worker_secret: secret || null,
      connected: false,
    });
    await qc.invalidateQueries({ queryKey: queryKeys.admin.relay() });
    toast("Relay saved");
    onClose();
  });
  return (
    <Dialog open onClose={onClose} title="Relay" onSubmit={submit} error={error} footer={<DialogFooter onClose={onClose} busy={busy} label="Save" />}>
      <Field label="Relay URL">
        <Input placeholder="https://relay.example.com" value={url} onChange={(e) => setUrl(e.target.value)} />
      </Field>
      <Field label="Worker secret">
        <Input type="password" placeholder="Unchanged" value={secret} onChange={(e) => setSecret(e.target.value)} />
      </Field>
      <Switch label="Use the relay" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
    </Dialog>
  );
}
