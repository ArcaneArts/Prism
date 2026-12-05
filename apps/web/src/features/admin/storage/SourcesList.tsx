import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Cloud, Folder, HardDrive, Plus, RefreshCw, Trash2 } from "lucide-react";
import type { SourceDto, StorageConnectionDto } from "@prism/api-client";
import { Badge, Button, EmptyState, List, ListRow, Switch, errorText, toast } from "@prism/ui";
import { invalidateMediaHomes, queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { RemoveDialog, RowAction, plural } from "../shared";

const CLOUD_HINT =
  "Cloud-only files (iCloud Drive and similar) are downloaded one at a time to read their tags, then removed again. Off: they are identified by name only.";

export function SourcesList({ sources, conns, onAdd }: { sources?: SourceDto[]; conns?: StorageConnectionDto[]; onAdd: () => void }) {
  const qc = useQueryClient();
  const [removing, setRemoving] = useState<SourceDto | null>(null);
  if (!sources) return null;
  if (sources.length === 0) {
    return (
      <EmptyState icon={HardDrive} title="No media folders">
        <Button size="sm" onClick={onAdd} className="mt-2">
          <Plus className="h-4 w-4" /> Add folder
        </Button>
      </EmptyState>
    );
  }
  const connName = (id?: string | null) => conns?.find((c) => c.id === id)?.name ?? "S3";

  async function setCloudDownloads(s: SourceDto, enabled: boolean) {
    // Optimistic, so the switch follows the click right away.
    qc.setQueryData<SourceDto[]>(queryKeys.admin.sources(), (prev) =>
      prev?.map((x) => (x.id === s.id ? { ...x, cloud_download_enabled: enabled } : x))
    );
    try {
      await prismClient.updateSource(s.id, { cloud_download_enabled: enabled });
    } catch (err) {
      toast(errorText(err), "error");
    }
    await qc.invalidateQueries({ queryKey: queryKeys.admin.sources() });
  }

  return (
    <>
      <List title="Sources">
        {sources.map((s) => (
          <ListRow
            key={s.id}
            icon={s.driver_kind === "s3" ? Cloud : Folder}
            title={
              <>
                {s.name}
                {s.driver_kind === "s3" && <Badge variant="outline">{connName(s.storage_connection_id)}</Badge>}
                {s.encrypt_s3 && <Badge variant="outline">Encrypted</Badge>}
                {s.status !== "online" && <Badge variant="warning">{s.status}</Badge>}
              </>
            }
            detail={s.last_error ? <span className="text-red-300">{s.last_error}</span> : s.root_path_or_prefix}
            data-testid={`source-row-${s.name}`}
            trailing={
              <>
                {s.driver_kind === "local_fs" && (
                  <Switch
                    label="Download cloud files"
                    title={CLOUD_HINT}
                    className="text-xs text-muted-foreground"
                    checked={s.cloud_download_enabled ?? true}
                    onChange={(e) => void setCloudDownloads(s, e.target.checked)}
                    data-testid={`source-cloud-toggle-${s.name}`}
                  />
                )}
                <RowAction
                  icon={RefreshCw}
                  label="Scan"
                  run={async () => {
                    const r = await prismClient.scanSource(s.id);
                    await qc.invalidateQueries({ queryKey: queryKeys.pending() });
                    return `${s.name}: ${r.total_objects} file${r.total_objects === 1 ? "" : "s"}`;
                  }}
                />
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={`Remove ${s.name}`}
                  title="Remove"
                  onClick={() => setRemoving(s)}
                  data-testid={`source-remove-${s.name}`}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </>
            }
          />
        ))}
      </List>
      {removing && (
        <RemoveDialog
          title={`Remove ${removing.name}?`}
          testid="source-remove"
          onClose={() => setRemoving(null)}
          remove={async () => {
            const r = await prismClient.deleteSource(removing.id, removing.encrypt_s3);
            await Promise.all([
              qc.invalidateQueries({ queryKey: queryKeys.admin.sources() }),
              qc.invalidateQueries({ queryKey: queryKeys.libraries() }),
              invalidateMediaHomes(qc, true),
            ]);
            toast(`${removing.name} removed: ${plural(r.files, "file")}, ${plural(r.items, "item")}`);
          }}
        >
          <p>
            Prism forgets this source and everything filed from it, including watch progress. The files stay where they are, and
            adding the source again files them again.
          </p>
          {removing.encrypt_s3 && (
            <p className="text-red-300">
              Prism encrypted the files in this bucket and holds the only keys. Removing the source deletes those keys, so the
              encrypted files can never be read again.
            </p>
          )}
        </RemoveDialog>
      )}
    </>
  );
}
