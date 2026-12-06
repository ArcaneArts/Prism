import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Checkbox, Dialog, Field, Input, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

export function UserDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [isAdmin, setIsAdmin] = useState(false);
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.createUser({
      username: username.trim(),
      display_name: displayName.trim() || username.trim(),
      password,
      is_admin: isAdmin,
      max_bitrate_bps: null,
      content_rating_limit: null,
    });
    await qc.invalidateQueries({ queryKey: queryKeys.admin.users() });
    toast(`Added ${username.trim()}`);
    onClose();
  });
  return (
    <Dialog open onClose={onClose} title="Add user" dismissible={false} onSubmit={submit} error={error} footer={<DialogFooter onClose={onClose} busy={busy} label="Add" />}>
      <Field label="Username">
        <Input value={username} onChange={(e) => setUsername(e.target.value)} required autoComplete="off" />
      </Field>
      <Field label="Display name">
        <Input placeholder={username} value={displayName} onChange={(e) => setDisplayName(e.target.value)} />
      </Field>
      <Field label="Password" hint="At least 6 characters">
        <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} required minLength={6} autoComplete="new-password" />
      </Field>
      <Checkbox label="Admin" checked={isAdmin} onChange={(e) => setIsAdmin(e.target.checked)} />
    </Dialog>
  );
}
