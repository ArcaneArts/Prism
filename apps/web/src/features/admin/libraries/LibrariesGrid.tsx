import { Library, Plus } from "lucide-react";
import type { LibraryDto } from "@prism/api-client";
import { Button, EmptyState, List } from "@prism/ui";
import { useLibraryStats, useSources, useStorageConnections } from "../../../lib/queries";
import { StorageList } from "../storage/StorageList";
import { LibraryCard } from "./LibraryCard";

/**
 * Admin > Libraries: a grid of wide library cards, each opening its library's page (where its
 * storage is managed). Storage no library files from any more is listed under them.
 */
export function LibrariesGrid({ libs, onAdd }: { libs?: LibraryDto[]; onAdd: () => void }) {
  // Polled: sizes and counts grow while storage scans.
  const stats = useLibraryStats(5000).data;
  const sources = useSources().data;
  const conns = useStorageConnections().data;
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
  const unattached = (sources ?? []).filter((s) => !libs.some((l) => l.sources.some((a) => a.source_id === s.id)));
  return (
    <div className="space-y-10">
      <div className="grid gap-4 lg:grid-cols-2 prism-stagger" data-testid="library-grid">
        {libs.map((l) => (
          <LibraryCard key={l.id} lib={l} stats={stats?.find((s) => s.library_id === l.id)} sources={sources} />
        ))}
      </div>
      {unattached.length > 0 && (
        <List title="Storage no library uses">
          <StorageList library={null} sources={unattached} libraries={libs} conns={conns} />
        </List>
      )}
    </div>
  );
}
