import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { FolderOpen } from "lucide-react";
import type { LibraryDto, StorageConnectionDto } from "@prism/api-client";
import { Button, Checkbox, Dialog, Field, Input, Segmented, Select, errorText, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, baseName } from "../shared";

const NEW_CONNECTION = "new";

/**
 * Adds storage to a library: a folder on the worker, or an S3 bucket (an existing connection's,
 * or new credentials entered here). The library files from it, scanning right away.
 */
export function AddStorageDialog({ library, conns, onClose }: { library: LibraryDto; conns: StorageConnectionDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [kind, setKind] = useState<"local_fs" | "s3">("local_fs");
  const [name, setName] = useState("");
  const [root, setRoot] = useState("");
  const [connId, setConnId] = useState(conns[0]?.id ?? NEW_CONNECTION);
  const [encrypt, setEncrypt] = useState(true);
  const [bucket, setBucket] = useState("");
  const [region, setRegion] = useState("us-east-1");
  const [endpoint, setEndpoint] = useState("");
  const [access, setAccess] = useState("");
  const [secret, setSecret] = useState("");
  const pickFolder = window.__PRISM_PLATFORM__?.pickLocalFolder;
  const newConnection = kind === "s3" && connId === NEW_CONNECTION;

  // Closes right away; the worker checks the folder in the background (a synced folder can take
  // a while to answer) and the result arrives as a toast.
  const submit = () => {
    const path = root.trim();
    const label = name.trim() || baseName(path) || (kind === "s3" ? bucket.trim() : "") || "Media";
    onClose();
    toast(`Adding ${label}…`);
    const add = async () => {
      let storageConnectionId: string | null = null;
      if (kind === "s3") {
        storageConnectionId = newConnection
          ? (
              await prismClient.createStorageConnection({
                name: bucket.trim(),
                endpoint_url: endpoint.trim() || null,
                region: region.trim() || "us-east-1",
                bucket: bucket.trim(),
                access_key_id: access.trim(),
                secret_access_key: secret,
                path_style: true,
                presign_public_endpoint_url: null,
              })
            ).id
          : connId;
      }
      const created = await prismClient.createSource({
        name: label,
        driver_kind: kind,
        storage_connection_id: storageConnectionId,
        encrypt_s3: kind === "s3" && encrypt,
        s3_filename_mode: "object_id",
        root_path_or_prefix: path,
        access_mode: "read_write",
        watch_enabled: kind === "local_fs",
      });
      // The library's sources as the worker has them now, plus this one.
      const current = (await prismClient.getLibraries()).find((l) => l.id === library.id)?.sources ?? library.sources;
      await prismClient.setLibrarySources(library.id, [
        ...current,
        { source_id: created.id, priority: current.length, include_globs: [], exclude_globs: [], allow_uploads: true },
      ]);
      return created;
    };
    add().then(
      async (created) => {
        await Promise.all(
          [queryKeys.admin.sources(), queryKeys.admin.connections(), queryKeys.libraries(), queryKeys.admin.libraryStats()].map(
            (queryKey) => qc.invalidateQueries({ queryKey }),
          ),
        );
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
      <Segmented
        value={kind}
        onChange={setKind}
        options={[
          { value: "local_fs", label: "Folder" },
          { value: "s3", label: "S3 bucket", testid: "admin-source-kind-s3" },
        ]}
      />
      {kind === "local_fs" ? (
        <Field label="Folder on the worker" hint="Absolute path, like ~/Movies or /Volumes/Media">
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
      ) : (
        <>
          {conns.length > 0 && (
            <Field label="Bucket">
              <Select value={connId} onChange={(e) => setConnId(e.target.value)} data-testid="admin-source-connection">
                {conns.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.bucket} ({c.endpoint_url ?? c.region})
                  </option>
                ))}
                <option value={NEW_CONNECTION}>Another bucket…</option>
              </Select>
            </Field>
          )}
          {newConnection && (
            <>
              <div className="grid grid-cols-2 gap-3">
                <Field label="Bucket name">
                  <Input value={bucket} onChange={(e) => setBucket(e.target.value)} required data-testid="admin-conn-bucket" />
                </Field>
                <Field label="Region">
                  <Input value={region} onChange={(e) => setRegion(e.target.value)} />
                </Field>
              </div>
              <Field label="Endpoint URL" hint="Leave empty for AWS">
                <Input placeholder="http://127.0.0.1:9000" value={endpoint} onChange={(e) => setEndpoint(e.target.value)} />
              </Field>
              <div className="grid grid-cols-2 gap-3">
                <Field label="Access key">
                  <Input value={access} onChange={(e) => setAccess(e.target.value)} required autoComplete="off" />
                </Field>
                <Field label="Secret key">
                  <Input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} required autoComplete="off" />
                </Field>
              </div>
            </>
          )}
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
