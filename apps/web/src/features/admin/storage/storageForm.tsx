import { useState } from "react";
import { FolderOpen } from "lucide-react";
import type { LibraryDto, SourceDto, StorageConnectionDto } from "@prism/api-client";
import { Button, Checkbox, Field, Input, Segmented, Select } from "@prism/ui";
import { prismClient } from "../../../lib/store";
import { baseName } from "../shared";

const NEW_CONNECTION = "new";

/** Where a library's files live: a folder on the worker, or an S3 bucket. */
export interface StorageDraft {
  kind: "local_fs" | "s3";
  name: string;
  /** The folder, or the prefix in the bucket. */
  root: string;
  /** An existing connection's id, or `new` for the credentials below. */
  connId: string;
  encrypt: boolean;
  bucket: string;
  region: string;
  endpoint: string;
  access: string;
  secret: string;
}

export function useStorageDraft(conns: StorageConnectionDto[]) {
  return useState<StorageDraft>(() => ({
    kind: "local_fs",
    name: "",
    root: "",
    connId: conns[0]?.id ?? NEW_CONNECTION,
    encrypt: true,
    bucket: "",
    region: "us-east-1",
    endpoint: "",
    access: "",
    secret: "",
  }));
}

/** The storage's name: as typed, else the folder's or the bucket's. */
export function storageLabel(draft: StorageDraft): string {
  return draft.name.trim() || baseName(draft.root.trim()) || (draft.kind === "s3" ? draft.bucket.trim() : "") || "Media";
}

/**
 * Creates the storage (and a new bucket connection when asked) and adds it to the library, which
 * scans it right away.
 */
export async function addStorage(library: LibraryDto, draft: StorageDraft): Promise<SourceDto> {
  let storageConnectionId: string | null = null;
  if (draft.kind === "s3") {
    storageConnectionId =
      draft.connId === NEW_CONNECTION
        ? (
            await prismClient.createStorageConnection({
              name: draft.bucket.trim(),
              endpoint_url: draft.endpoint.trim() || null,
              region: draft.region.trim() || "us-east-1",
              bucket: draft.bucket.trim(),
              access_key_id: draft.access.trim(),
              secret_access_key: draft.secret,
              path_style: true,
              presign_public_endpoint_url: null,
            })
          ).id
        : draft.connId;
  }
  const created = await prismClient.createSource({
    name: storageLabel(draft),
    driver_kind: draft.kind,
    storage_connection_id: storageConnectionId,
    encrypt_s3: draft.kind === "s3" && draft.encrypt,
    s3_filename_mode: "object_id",
    root_path_or_prefix: draft.root.trim(),
    access_mode: "read_write",
    watch_enabled: draft.kind === "local_fs",
  });
  // The library's sources as the worker has them now, plus this one.
  const current = (await prismClient.getLibraries()).find((l) => l.id === library.id)?.sources ?? library.sources;
  await prismClient.setLibrarySources(library.id, [
    ...current,
    { source_id: created.id, priority: current.length, include_globs: [], exclude_globs: [], allow_uploads: true },
  ]);
  return created;
}

/** The fields for a {@link StorageDraft}: folder or bucket, and a name. */
export function StorageFields({
  draft,
  onChange,
  conns,
}: {
  draft: StorageDraft;
  onChange: (next: StorageDraft) => void;
  conns: StorageConnectionDto[];
}) {
  const set = (patch: Partial<StorageDraft>) => onChange({ ...draft, ...patch });
  const pickFolder = window.__PRISM_PLATFORM__?.pickLocalFolder;
  const newConnection = draft.kind === "s3" && draft.connId === NEW_CONNECTION;
  return (
    <>
      <Segmented
        value={draft.kind}
        onChange={(kind) => set({ kind })}
        options={[
          { value: "local_fs", label: "Folder", testid: "admin-source-kind-folder" },
          { value: "s3", label: "S3 bucket", testid: "admin-source-kind-s3" },
        ]}
      />
      {draft.kind === "local_fs" ? (
        <Field label="Folder on the worker" hint="Absolute path, like ~/Movies or /Volumes/Media">
          <div className="flex gap-2">
            <Input
              placeholder="/path/to/media"
              value={draft.root}
              onChange={(e) => set({ root: e.target.value })}
              required
              data-testid="admin-source-root"
            />
            {pickFolder && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-9 shrink-0"
                onClick={async () => {
                  const picked = await pickFolder();
                  if (picked) set({ root: picked });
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
              <Select value={draft.connId} onChange={(e) => set({ connId: e.target.value })} data-testid="admin-source-connection">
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
                  <Input value={draft.bucket} onChange={(e) => set({ bucket: e.target.value })} required data-testid="admin-conn-bucket" />
                </Field>
                <Field label="Region">
                  <Input value={draft.region} onChange={(e) => set({ region: e.target.value })} />
                </Field>
              </div>
              <Field label="Endpoint URL" hint="Leave empty for AWS">
                <Input placeholder="http://127.0.0.1:9000" value={draft.endpoint} onChange={(e) => set({ endpoint: e.target.value })} />
              </Field>
              <div className="grid grid-cols-2 gap-3">
                <Field label="Access key">
                  <Input value={draft.access} onChange={(e) => set({ access: e.target.value })} required autoComplete="off" />
                </Field>
                <Field label="Secret key">
                  <Input type="password" value={draft.secret} onChange={(e) => set({ secret: e.target.value })} required autoComplete="off" />
                </Field>
              </div>
            </>
          )}
          <Field label="Prefix">
            <Input placeholder="movies/" value={draft.root} onChange={(e) => set({ root: e.target.value })} required data-testid="admin-source-root" />
          </Field>
          <Checkbox label="Encrypt files stored in the bucket" checked={draft.encrypt} onChange={(e) => set({ encrypt: e.target.checked })} />
        </>
      )}
      <Field label="Name">
        <Input
          placeholder={baseName(draft.root.trim()) || "Movies"}
          value={draft.name}
          onChange={(e) => set({ name: e.target.value })}
          data-testid="admin-source-name"
        />
      </Field>
    </>
  );
}
