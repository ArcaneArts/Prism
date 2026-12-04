import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import type { SourceDto } from "@prism/api-client";
import { Button, Checkbox, Dialog, Field, Input, Select, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { CONTENT_TYPES, DialogFooter, useSubmit, type ContentType } from "../shared";

export function LibraryDialog({ sources, onClose, onAddSource }: { sources: SourceDto[]; onClose: () => void; onAddSource: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [type, setType] = useState<ContentType>("mixed");
  const [picked, setPicked] = useState<string[]>(sources.length === 1 ? [sources[0]!.id] : []);
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.createLibrary({
      name: name.trim(),
      content_type: type,
      description: null,
      default_upload_source_id: picked[0] ?? null,
      default_upload_subpath: null,
      sources: picked.map((sid, idx) => ({
        source_id: sid,
        priority: idx,
        include_globs: [],
        exclude_globs: [],
        allow_uploads: true,
      })),
    });
    await Promise.all(
      [queryKeys.libraries(), queryKeys.pending(), queryKeys.watchHomeAll()].map((queryKey) => qc.invalidateQueries({ queryKey }))
    );
    toast(picked.length ? `Created ${name.trim()}; scanning` : `Created ${name.trim()}`);
    onClose();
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
      <div className="space-y-1.5">
        <span className="text-xs font-medium text-muted-foreground">Sources</span>
        {sources.length === 0 ? (
          <div className="space-y-2 text-sm">
            <p>No sources yet.</p>
            <Button type="button" size="sm" variant="outline" onClick={onAddSource}>
              <Plus className="h-4 w-4" /> Add folder
            </Button>
          </div>
        ) : (
          <div className="-mx-3 space-y-0.5">
            {sources.map((s) => (
              <Checkbox
                key={s.id}
                className="flex w-full gap-3 rounded-lg px-3 py-2 hover:bg-white/[0.04]"
                checked={picked.includes(s.id)}
                onChange={(e) => setPicked((prev) => (e.target.checked ? [...prev, s.id] : prev.filter((id) => id !== s.id)))}
                label={<span className="block font-medium">{s.name}</span>}
                hint={s.root_path_or_prefix}
              />
            ))}
          </div>
        )}
      </div>
    </Dialog>
  );
}
