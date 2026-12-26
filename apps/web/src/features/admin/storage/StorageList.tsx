import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Cloud, Folder, RefreshCw, Trash2 } from "lucide-react";
import type { LibraryDto, LibraryStatsDto, SourceDto, SourceScanningDto, StorageConnectionDto } from "@prism/api-client";
import { Badge, Button, Dialog, Field, List, ListRow, Select, Switch, errorText, toast } from "@prism/ui";
import { formatBytes } from "../../../lib/format";
import { invalidateMediaHomes, invalidateScanResults, queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { RemoveDialog, RowAction, plural } from "../shared";

const CLOUD_HINT =
  "Cloud-only files (iCloud Drive and similar) are downloaded one at a time to read their tags, then removed again. Off: they are identified by name only.";

const SCAN_HINT = "When Prism looks for new files here. A folder is also scanned as soon as something in it changes.";
const MANUAL = "manual";
const AUTOMATIC = "automatic";
const SCAN_INTERVALS = [
  { seconds: 15 * 60, label: "Scans every 15 minutes" },
  { seconds: 6 * 3600, label: "Scans every 6 hours" },
  { seconds: 24 * 3600, label: "Scans every day" },
];

function scanChoice(source: SourceDto): string {
  if (!source.watch_enabled) return MANUAL;
  return source.scan_interval_secs ? String(source.scan_interval_secs) : AUTOMATIC;
}

function scanningFor(choice: string): SourceScanningDto {
  if (choice === MANUAL) return { automatic: false };
  return { automatic: true, interval_secs: choice === AUTOMATIC ? null : Number(choice) };
}

function ScanSelect({ source, onChange }: { source: SourceDto; onChange: (scanning: SourceScanningDto) => void }) {
  const value = scanChoice(source);
  const seconds = Number(value);
  // The API takes any interval.
  const other = seconds > 0 && !SCAN_INTERVALS.some((entry) => entry.seconds === seconds);
  return (
    <Select
      compact
      quiet
      className="w-44"
      aria-label={`When to scan ${source.name}`}
      title={SCAN_HINT}
      value={value}
      onChange={(event) => onChange(scanningFor(event.target.value))}
      data-testid={`source-scan-select-${source.name}`}
    >
      <option value={AUTOMATIC}>Scans by itself</option>
      {SCAN_INTERVALS.map((entry) => (
        <option key={entry.seconds} value={entry.seconds}>
          {entry.label}
        </option>
      ))}
      {other && <option value={value}>{`Scans every ${plural(Math.round(seconds / 60), "minute")}`}</option>}
      <option value={MANUAL}>Scans only on request</option>
    </Select>
  );
}

interface CorsResult {
  name: string;
  message: string;
  ok: boolean;
  json: string;
}

/**
 * A library's storage: each folder or bucket it files from, with its files and size. `library`
 * null lists storage no library uses any more (left from a removed library).
 *
 * Removing storage only one library uses forgets it and everything filed from it; storage
 * another library shares is only taken out of this one.
 */
export function StorageList({
  library,
  sources,
  libraries,
  conns,
  stats,
}: {
  library: LibraryDto | null;
  sources: SourceDto[];
  libraries: LibraryDto[];
  conns?: StorageConnectionDto[];
  stats?: LibraryStatsDto;
}) {
  const qc = useQueryClient();
  const [removing, setRemoving] = useState<SourceDto | null>(null);
  const [cors, setCors] = useState<CorsResult | null>(null);
  const conn = (id?: string | null) => conns?.find((c) => c.id === id);
  const sharedWith = (s: SourceDto) => libraries.filter((l) => l.id !== library?.id && l.sources.some((a) => a.source_id === s.id));
  const refresh = () =>
    Promise.all([
      qc.invalidateQueries({ queryKey: queryKeys.admin.sources() }),
      qc.invalidateQueries({ queryKey: queryKeys.libraries() }),
      qc.invalidateQueries({ queryKey: queryKeys.admin.libraryStats() }),
    ]);

  async function change(s: SourceDto, shown: Partial<SourceDto>, request: Parameters<typeof prismClient.updateSource>[1]) {
    // Optimistic, so the control follows the click right away.
    qc.setQueryData<SourceDto[]>(queryKeys.admin.sources(), (prev) => prev?.map((x) => (x.id === s.id ? { ...x, ...shown } : x)));
    try {
      await prismClient.updateSource(s.id, request);
    } catch (err) {
      toast(errorText(err), "error");
    }
    await qc.invalidateQueries({ queryKey: queryKeys.admin.sources() });
  }

  async function test(s: SourceDto) {
    const c = conn(s.storage_connection_id);
    if (!c) return;
    try {
      const res = await prismClient.testStorageConnection(c.id);
      setCors({ name: c.bucket, message: res.message, ok: res.ok, json: JSON.stringify(res.recommended_cors_json, null, 2) });
    } catch (err) {
      toast(errorText(err), "error");
    }
  }

  const shared = removing ? sharedWith(removing) : [];
  return (
    <>
      <List>
        {sources.map((s) => {
          const own = stats?.sources.find((x) => x.source_id === s.id);
          const c = conn(s.storage_connection_id);
          const where = s.driver_kind === "s3" ? `${c?.bucket ?? "S3"}/${s.root_path_or_prefix}` : s.root_path_or_prefix;
          return (
            <ListRow
              key={s.id}
              icon={s.driver_kind === "s3" ? Cloud : Folder}
              title={
                <>
                  {s.name}
                  {s.encrypt_s3 && <Badge variant="outline">Encrypted</Badge>}
                  {s.status !== "online" && <Badge variant="warning">{s.status}</Badge>}
                  {sharedWith(s).length > 0 && <Badge variant="outline">Shared</Badge>}
                </>
              }
              detail={
                s.last_error ? (
                  <span className="block select-text whitespace-normal text-danger">{s.last_error}</span>
                ) : own ? (
                  `${where} · ${plural(own.file_count, "file")} · ${formatBytes(own.total_bytes)}`
                ) : (
                  where
                )
              }
              data-testid={`source-row-${s.name}`}
              trailing={
                <>
                  <ScanSelect
                    source={s}
                    onChange={(scanning) =>
                      void change(s, { watch_enabled: scanning.automatic, scan_interval_secs: scanning.interval_secs }, { scanning })
                    }
                  />
                  {s.driver_kind === "local_fs" && (
                    <Switch
                      label="Download cloud files"
                      title={CLOUD_HINT}
                      className="text-xs text-muted-foreground"
                      checked={s.cloud_download_enabled ?? true}
                      onChange={(e) => {
                        const enabled = { cloud_download_enabled: e.target.checked };
                        void change(s, enabled, enabled);
                      }}
                      data-testid={`source-cloud-toggle-${s.name}`}
                    />
                  )}
                  {s.driver_kind === "s3" && c && (
                    <Button size="sm" variant="outline" onClick={() => void test(s)} data-testid={`source-test-${s.name}`}>
                      Test
                    </Button>
                  )}
                  <RowAction
                    icon={RefreshCw}
                    label="Scan"
                    run={async () => {
                      try {
                        const report = await prismClient.scanSource(s.id);
                        return `${s.name}: ${plural(report.total_objects, "file")}`;
                      } finally {
                        await invalidateScanResults(qc);
                      }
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
          );
        })}
      </List>

      {removing && library && shared.length > 0 ? (
        <RemoveDialog
          title={`Take ${removing.name} out of ${library.name}?`}
          testid="source-remove"
          onClose={() => setRemoving(null)}
          remove={async () => {
            await prismClient.setLibrarySources(
              library.id,
              library.sources.filter((a) => a.source_id !== removing.id),
            );
            await Promise.all([refresh(), invalidateMediaHomes(qc, true)]);
            toast(`${removing.name} taken out of ${library.name}`);
          }}
        >
          <p>{shared.map((l) => l.name).join(", ")} still files from it, so its files and progress stay in Prism.</p>
        </RemoveDialog>
      ) : (
        removing && (
          <RemoveDialog
            title={`Remove ${removing.name}?`}
            testid="source-remove"
            uploadTarget="source"
            onClose={() => setRemoving(null)}
            remove={async () => {
              const r = await prismClient.deleteSource(removing.id, removing.encrypt_s3);
              await Promise.all([refresh(), invalidateMediaHomes(qc, true)]);
              toast(`${removing.name} removed: ${plural(r.files, "file")}, ${plural(r.items, "item")}`);
            }}
          >
            <p>
              Prism forgets this storage and everything filed from it, including watch progress. The files stay where they are, and
              adding the storage again files them again.
            </p>
            {removing.encrypt_s3 && (
              <p className="text-danger">
                Prism encrypted the files in this bucket and holds the only keys. Removing the storage deletes those keys, so the
                encrypted files can never be read again.
              </p>
            )}
          </RemoveDialog>
        )
      )}

      <Dialog
        open={cors !== null}
        onClose={() => setCors(null)}
        title={cors?.name ?? ""}
        footer={
          <Button size="sm" onClick={() => setCors(null)}>
            Done
          </Button>
        }
      >
        <Badge variant={cors?.ok ? "success" : "warning"}>{cors?.message}</Badge>
        <Field label="Recommended bucket CORS">
          <pre className="max-h-64 overflow-auto rounded-md bg-popover p-3 text-[11px]">{cors?.json}</pre>
        </Field>
      </Dialog>
    </>
  );
}
