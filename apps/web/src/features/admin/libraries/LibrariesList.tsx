import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Library, Plus, RefreshCw, RotateCcw, Trash2 } from "lucide-react";
import type { LibraryDto, SourceDto } from "@prism/api-client";
import { Badge, Button, EmptyState, List, ListRow, toast } from "@prism/ui";
import { invalidateMediaHomes, queryKeys, useJobs } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { CONTENT_TYPES, RemoveDialog, RowAction, plural } from "../shared";
import { ReidentifyDialog } from "./ReidentifyDialog";

export function LibrariesList({ libs, sources, onAdd }: { libs?: LibraryDto[]; sources?: SourceDto[]; onAdd: () => void }) {
  const qc = useQueryClient();
  const [confirming, setConfirming] = useState<LibraryDto | null>(null);
  const [removing, setRemoving] = useState<LibraryDto | null>(null);
  // Re-identify jobs started here, by library, until they finish.
  const [running, setRunning] = useState<Record<string, string>>({});
  const jobs = useJobs(Object.keys(running).length > 0 ? 1500 : false).data;

  useEffect(() => {
    if (!jobs) return;
    const finished = Object.entries(running).filter(([, jobId]) => {
      const job = jobs.find((j) => j.id === jobId);
      return job && (job.state === "succeeded" || job.state === "failed");
    });
    if (finished.length === 0) return;
    for (const [libId, jobId] of finished) {
      const name = libs?.find((l) => l.id === libId)?.name ?? "Library";
      const failed = jobs.find((j) => j.id === jobId)?.state === "failed";
      toast(failed ? `Rescanning ${name} failed` : `${name} rescanned`, failed ? "error" : undefined);
    }
    setRunning((prev) => Object.fromEntries(Object.entries(prev).filter(([libId]) => !finished.some(([id]) => id === libId))));
    void invalidateMediaHomes(qc, true);
  }, [jobs, running, libs, qc]);

  if (!libs) return null;
  if (libs.length === 0) {
    return (
      <EmptyState icon={Library} title="No libraries">
        <Button size="sm" onClick={onAdd} className="mt-2">
          <Plus className="h-4 w-4" /> New library
        </Button>
      </EmptyState>
    );
  }
  const sourceNames = (l: LibraryDto) =>
    l.sources
      .map((a) => sources?.find((s) => s.id === a.source_id)?.name)
      .filter(Boolean)
      .join(", ") || "No sources";

  return (
    <>
      <List title="Libraries">
        {libs.map((l) => {
          const jobId = running[l.id];
          const progress = jobId ? (jobs?.find((j) => j.id === jobId)?.progress_pct ?? 0) : null;
          return (
            <ListRow
              key={l.id}
              icon={Library}
              title={
                <>
                  {l.name}
                  <Badge variant="outline">{CONTENT_TYPES.find((t) => t.value === l.content_type)?.label ?? l.content_type}</Badge>
                </>
              }
              detail={sourceNames(l)}
              data-testid={`library-row-${l.name}`}
              trailing={
                <>
                  {progress !== null ? (
                    <Badge variant="default" data-testid={`library-reidentify-progress-${l.name}`}>
                      Rescanning {Math.round(progress)}%
                    </Badge>
                  ) : (
                    <Button size="sm" variant="outline" onClick={() => setConfirming(l)} data-testid={`library-reidentify-${l.name}`}>
                      <RotateCcw className="h-3.5 w-3.5" /> Rescan all
                    </Button>
                  )}
                  <RowAction
                    icon={RefreshCw}
                    label="Scan"
                    run={async () => {
                      await prismClient.scanLibrary(l.id);
                      await qc.invalidateQueries({ queryKey: queryKeys.pending() });
                      return `Scanning ${l.name}`;
                    }}
                  />
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label={`Remove ${l.name}`}
                    title="Remove"
                    onClick={() => setRemoving(l)}
                    data-testid={`library-remove-${l.name}`}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </>
              }
            />
          );
        })}
      </List>
      {confirming && (
        <ReidentifyDialog
          library={confirming}
          onStarted={(jobId) => setRunning((prev) => ({ ...prev, [confirming.id]: jobId }))}
          onClose={() => setConfirming(null)}
        />
      )}
      {removing && (
        <RemoveDialog
          title={`Remove ${removing.name}?`}
          testid="library-remove"
          onClose={() => setRemoving(null)}
          remove={async () => {
            const r = await prismClient.deleteLibrary(removing.id);
            await Promise.all([qc.invalidateQueries({ queryKey: queryKeys.libraries() }), invalidateMediaHomes(qc, true)]);
            toast(`${removing.name} removed: ${plural(r.items, "item")}`);
          }}
        >
          <p>
            Everything filed in this library leaves Prism, with its watch progress and playlist entries. Its sources and their
            files stay.
          </p>
        </RemoveDialog>
      )}
    </>
  );
}
