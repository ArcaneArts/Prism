import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Dialog, Field, Input, Select } from "@prism/ui";
import { openLibrary } from "../../../lib/detailStore";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { CONTENT_TYPES, DialogFooter, useSubmit, type ContentType } from "../shared";

/** Names a new library and picks its type, then opens its page to add storage. */
export function LibraryDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [type, setType] = useState<ContentType>("mixed");
  const { busy, error, submit } = useSubmit(async () => {
    const created = await prismClient.createLibrary({
      name: name.trim(),
      content_type: type,
      description: null,
      default_upload_source_id: null,
      default_upload_subpath: null,
      sources: [],
    });
    await Promise.all([queryKeys.libraries(), queryKeys.admin.libraryStats()].map((queryKey) => qc.invalidateQueries({ queryKey })));
    onClose();
    openLibrary(created.id);
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title="New library"
      onSubmit={submit}
      error={error}
      footer={<DialogFooter onClose={onClose} busy={busy} label="Create" testid="admin-lib-submit" />}
      data-testid="admin-library-dialog"
    >
      <Field label="Name">
        <Input value={name} onChange={(e) => setName(e.target.value)} required data-testid="admin-lib-name" />
      </Field>
      <Field label="Content">
        <Select value={type} onChange={(e) => setType(e.target.value as ContentType)} data-testid="admin-lib-type">
          {CONTENT_TYPES.map((t) => (
            <option key={t.value} value={t.value}>
              {t.label}
            </option>
          ))}
        </Select>
      </Field>
    </Dialog>
  );
}
