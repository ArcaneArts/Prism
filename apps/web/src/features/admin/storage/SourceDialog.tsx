import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Cloud, FolderOpen } from "lucide-react";
import type { StorageConnectionDto } from "@prism/api-client";
import { Button, Checkbox, Dialog, Field, Input, Segmented, Select, errorText, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, baseName } from "../shared";

export function SourceDialog({
  conns,
  onClose,
  onAddConnection,
}: {
  conns: StorageConnectionDto[];
  onClose: () => void;
  onAddConnection: () => void;
}) {
  const qc = useQueryClient();
  const [kind, setKind] = useState<"local_fs" | "s3">("local_fs");
  const [name, setName] = useState("");
  const [root, setRoot] = useState("");
  const [connId, setConnId] = useState(conns[0]?.id ?? "");
  const [encrypt, setEncrypt] = useState(true);
  const pickFolder = window.__PRISM_PLATFORM__?.pickLocalFolder;

  // Closes right away; the worker checks the folder in the background (a synced folder can take a
  // while to answer) and the result arrives as a toast.
  const submit = () => {
    const path = root.trim();
    const label = name.trim() || baseName(path) || "Media";
    onClose();
    toast(`Adding ${label}…`);
    prismClient
      .createSource({
        name: label,
        driver_kind: kind,
        storage_connection_id: kind === "s3" ? connId || null : null,
        encrypt_s3: kind === "s3" && encrypt,
        s3_filename_mode: "object_id",
        root_path_or_prefix: path,
        access_mode: "read_write",
        watch_enabled: kind === "local_fs",
      })
      .then(
        async (created) => {
          await qc.invalidateQueries({ queryKey: queryKeys.admin.sources() });
          toast(`Added ${created.name}`);
        },
        (err: unknown) => toast(`Couldn't add ${label}: ${errorText(err)}`, "error"),
      );
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Add source"
      onSubmit={submit}
      footer={<DialogFooter onClose={onClose} busy={false} label="Add" testid="admin-source-submit" />}
      data-testid="admin-source-dialog"
    >
      <Segmented
        value={kind}
        onChange={setKind}
        options={[
          { value: "local_fs", label: "Folder" },
          { value: "s3", label: "S3 bucket", testid: "admin-source-kind-s3" },
        ]}
      />
      {kind === "local_fs" ? (
        <Field label="Folder on the worker" hint="An absolute path the worker can read, e.g. /Volumes/Media/Movies or ~/Movies">
          <div className="flex gap-2">
            <Input placeholder="/path/to/media" value={root} onChange={(e) => setRoot(e.target.value)} required data-testid="admin-source-root" />
            {pickFolder && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-9 shrink-0"
                onClick={async () => {
                  const picked = await pickFolder();
                  if (picked) setRoot(picked);
                }}
              >
                <FolderOpen className="h-4 w-4" /> Browse
              </Button>
            )}
          </div>
        </Field>
      ) : conns.length === 0 ? (
        <div className="space-y-2 text-sm">
          <p>Add an S3 connection first.</p>
          <Button type="button" size="sm" variant="outline" onClick={onAddConnection}>
            <Cloud className="h-4 w-4" /> Add S3 connection
          </Button>
        </div>
      ) : (
        <>
          <Field label="Connection">
            <Select value={connId} onChange={(e) => setConnId(e.target.value)}>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name} ({c.bucket})
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Prefix">
            <Input placeholder="movies/" value={root} onChange={(e) => setRoot(e.target.value)} required data-testid="admin-source-root" />
          </Field>
          <Checkbox label="Encrypt files stored in the bucket" checked={encrypt} onChange={(e) => setEncrypt(e.target.checked)} />
        </>
      )}
      <Field label="Name">
        <Input placeholder={baseName(root.trim()) || "Movies"} value={name} onChange={(e) => setName(e.target.value)} data-testid="admin-source-name" />
      </Field>
    </Dialog>
  );
}
