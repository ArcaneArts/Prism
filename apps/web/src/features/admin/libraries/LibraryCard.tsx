import { Cloud, Folder, Library } from "lucide-react";
import type { LibraryDto, LibraryStatsDto, SourceDto } from "@prism/api-client";
import { ArtworkImage, cn } from "@prism/ui";
import { openLibrary } from "../../../lib/detailStore";
import { formatBytes } from "../../../lib/format";
import { kindCount, mediaCount, typeLabel, useLibraryLook } from "./look";

/**
 * A wide library card: its picture (or icon) over a blur of itself in the library's color, its
 * size and item count up front, what it holds by kind, and the storage it files from.
 * Opens the library's page.
 */
export function LibraryCard({ lib, stats, sources }: { lib: LibraryDto; stats?: LibraryStatsDto; sources?: SourceDto[] }) {
  const { image, color } = useLibraryLook(lib);
  const kinds = (stats?.items ?? [])
    .map((k) => kindCount(k.item_kind, k.count))
    .filter((k): k is string => k !== null)
    .slice(0, 4);
  const storage = lib.sources.map((a) => ({
    source: sources?.find((s) => s.id === a.source_id),
    bytes: stats?.sources.find((s) => s.source_id === a.source_id)?.total_bytes ?? 0,
  }));
  const items = mediaCount(stats);

  return (
    <button
      type="button"
      onClick={() => openLibrary(lib.id)}
      data-testid={`library-card-${lib.name}`}
      className="group relative isolate flex min-h-48 w-full flex-col gap-5 overflow-hidden rounded-2xl p-5 text-left ring-1 ring-wash/[0.07] transition duration-300 hover:-translate-y-0.5 hover:ring-wash/15 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-wash/50 sm:flex-row"
      style={{ background: `color-mix(in oklab, ${color} 16%, var(--color-background))` }}
    >
      {/* The picture, blurred into the card; then the color glowing in from the corner. */}
      {image && (
        <ArtworkImage src={image} alt="" aria-hidden className="absolute inset-0 -z-20 size-full scale-125 object-cover opacity-45 blur-3xl saturate-150 transition-opacity duration-500 group-hover:opacity-60" />
      )}
      <div
        aria-hidden
        className="absolute inset-0 -z-10"
        style={{
          background: `radial-gradient(120% 130% at 0% 0%, color-mix(in oklab, ${color} 45%, transparent), transparent 60%), radial-gradient(90% 90% at 100% 100%, color-mix(in oklab, ${color} 18%, transparent), transparent 70%), linear-gradient(to bottom right, transparent 40%, color-mix(in oklab, var(--color-background) 35%, transparent))`,
        }}
      />

      <div
        className="relative grid size-24 shrink-0 place-items-center overflow-hidden rounded-xl shadow-xl shadow-black/40 ring-1 ring-white/10 sm:size-28"
        style={{ background: `linear-gradient(150deg, color-mix(in oklab, ${color} 70%, #000), color-mix(in oklab, ${color} 25%, #000))` }}
      >
        {image ? (
          <ArtworkImage src={image} alt="" className="size-full object-cover" />
        ) : (
          <Library className="size-10" style={{ color: `color-mix(in oklab, ${color} 30%, #fff)` }} />
        )}
      </div>

      <div className="flex min-w-0 flex-1 flex-col gap-3">
        <div className="min-w-0">
          <div className="text-[11px] font-semibold uppercase tracking-[0.16em]" style={{ color: `color-mix(in oklab, ${color} 45%, var(--tint-ink))` }}>
            {typeLabel(lib)}
          </div>
          <div className="truncate text-2xl font-bold tracking-tight">{lib.name}</div>
        </div>

        <div className="flex items-baseline gap-4" data-testid={`library-card-stats-${lib.name}`}>
          <Stat value={stats ? formatBytes(stats.total_bytes) : "—"} label="on disk" />
          <Stat value={stats ? items.toLocaleString() : "—"} label={items === 1 ? "item" : "items"} />
          {stats && stats.pending_count > 0 && (
            <Stat value={stats.pending_count.toLocaleString()} label="pending" className="text-warn" />
          )}
        </div>

        {kinds.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {kinds.map((k) => (
              <span key={k} className="rounded-full bg-wash/[0.08] px-2.5 py-0.5 text-xs text-[color-mix(in_oklab,var(--color-foreground)_85%,transparent)] backdrop-blur-sm">
                {k}
              </span>
            ))}
          </div>
        )}

        <div className="mt-auto flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
          {storage.length === 0 ? (
            <span>No storage yet</span>
          ) : (
            storage.map(({ source, bytes }, i) => {
              const Icon = source?.driver_kind === "s3" ? Cloud : Folder;
              return (
                <span key={source?.id ?? i} className="flex min-w-0 items-center gap-1.5">
                  <Icon className="size-3.5 shrink-0" />
                  <span className="truncate">{source?.name ?? "Storage"}</span>
                  <span className="tabular-nums opacity-70">{formatBytes(bytes)}</span>
                </span>
              );
            })
          )}
        </div>
      </div>
    </button>
  );
}

function Stat({ value, label, className }: { value: string; label: string; className?: string }) {
  return (
    <span className={cn("flex items-baseline gap-1.5", className)}>
      <span className="text-2xl font-semibold tabular-nums tracking-tight">{value}</span>
      <span className="text-xs text-muted-foreground">{label}</span>
    </span>
  );
}
