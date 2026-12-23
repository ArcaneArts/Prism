import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { HardDrive, Inbox, Library, Pencil, Plus, RefreshCw, RotateCcw, Trash2 } from "lucide-react";
import type { LibraryDto } from "@prism/api-client";
import { ArtworkImage, EmptyState, Field, Select, Skeleton, cn, toast } from "@prism/ui";
import { AppearanceDialog } from "../../../components/AppearanceDialog";
import { ActivitySection } from "../../import";
import { goBack } from "../../../lib/detailStore";
import { formatBytes } from "../../../lib/format";
import { navigateTo } from "../../../lib/navigation";
import {
  invalidateMediaHomes,
  invalidateScanResults,
  queryKeys,
  useJobs,
  useLibraries,
  useLibraryStats,
  useSources,
  useStorageConnections,
} from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DetailFrame, DetailHero } from "../../detail/DetailHero";
import { DetailBody, DetailSection, HeroIconButton, PlayButton } from "../../detail/parts";
import { CONTENT_TYPES, RemoveDialog, plural, type ContentType } from "../shared";
import { AddStorageDialog } from "../storage/AddStorageDialog";
import { StorageList } from "../storage/StorageList";
import { kindName, mediaCount, typeLabel, useLibraryLook } from "./look";
import { ReidentifyDialog } from "./ReidentifyDialog";

type Open = "storage" | "edit" | "rescan" | "remove" | null;

/**
 * A library's page, in its color (chosen, else its picture's, else the app's violet): its size
 * and contents, and the storage it files from, which is added and removed here.
 */
export function LibraryPage({ id }: { id: string }) {
  const libraries = useLibraries().data;
  const lib = libraries?.find((l) => l.id === id);
  if (!libraries) return <Skeleton className="m-10 h-64" />;
  if (!lib) return <EmptyState icon={Library} title="This library is gone" />;
  return <LibraryView lib={lib} libraries={libraries} />;
}

function LibraryView({ lib, libraries }: { lib: LibraryDto; libraries: LibraryDto[] }) {
  const qc = useQueryClient();
  const { image, color } = useLibraryLook(lib);
  const stats = useLibraryStats(4000).data?.find((s) => s.library_id === lib.id);
  const allSources = useSources().data;
  const conns = useStorageConnections().data;
  const [open, setOpen] = useState<Open>(null);
  const [jobId, setJobId] = useState<string | null>(null);
  const job = useJobs(jobId ? 1500 : false).data?.find((j) => j.id === jobId);

  useEffect(() => {
    if (!job || (job.state !== "succeeded" && job.state !== "failed")) return;
    if (job.state === "failed") {
      const reason = job.error_message?.startsWith("storage error: ") ? job.error_message.slice("storage error: ".length) : "";
      toast(reason ? `Rescan incomplete. ${reason}` : `Rescanning ${lib.name} failed`, "error");
    } else toast(`${lib.name} rescanned`);
    setJobId(null);
    void invalidateMediaHomes(qc);
    void invalidateScanResults(qc);
  }, [job, lib.name, qc]);

  const sources = lib.sources
    .map((a) => allSources?.find((s) => s.id === a.source_id))
    .filter((s): s is NonNullable<typeof s> => Boolean(s));
  const items = mediaCount(stats);
  const kinds = (stats?.items ?? [])
    .map((k) => ({ kind: k.item_kind, label: kindName(k.item_kind, k.count), count: k.count }))
    .filter((k): k is { kind: typeof k.kind; label: string; count: number } => k.label !== null);

  const scan = async () => {
    try {
      await prismClient.scanLibrary(lib.id);
      toast(`Scanned ${lib.name}`);
    } catch (err) {
      toast(err instanceof Error ? err.message.replace(/^storage error: /, "") : "Scan failed", "error");
    } finally {
      await invalidateScanResults(qc);
    }
  };

  return (
    <DetailFrame accentFrom={image} color={lib.color} testid="library-page">
      <DetailHero
        kicker={`Library · ${typeLabel(lib)}`}
        title={lib.name}
        cover={image}
        coverShape="square"
        placeholder={<LibraryArt color={color} />}
        meta={[
          stats && formatBytes(stats.total_bytes),
          stats && plural(stats.file_count, "file"),
          stats && plural(items, "item"),
          plural(sources.length, "storage location"),
          job && `Rescanning ${Math.round(job.progress_pct ?? 0)}%`,
        ]}
        actions={
          <>
            <PlayButton label="Add storage" icon={Plus} onClick={() => setOpen("storage")} testid="library-add-source" />
            <HeroIconButton icon={RefreshCw} label="Scan" onClick={() => void scan()} testid="library-scan" />
            <HeroIconButton icon={RotateCcw} label="Rescan all" onClick={() => setOpen("rescan")} testid={`library-reidentify-${lib.name}`} />
            <HeroIconButton icon={Pencil} label="Edit" onClick={() => setOpen("edit")} testid="library-edit" />
            <HeroIconButton icon={Trash2} label="Remove" onClick={() => setOpen("remove")} testid={`library-remove-${lib.name}`} />
          </>
        }
      />
      <DetailBody>
        <ActivitySection libraryId={lib.id} compact />

        <DetailSection title="Storage" testid="library-storage">
          {sources.length === 0 ? (
            <EmptyState icon={HardDrive} title="No storage yet" className="py-8" />
          ) : (
            <StorageList library={lib} sources={sources} libraries={libraries} conns={conns} stats={stats} />
          )}
        </DetailSection>

        <DetailSection title="Contents" testid="library-contents">
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4 prism-stagger">
            {stats && stats.pending_count > 0 && (
              <Tile
                value={stats.pending_count}
                label="pending"
                icon={Inbox}
                className="text-warn"
                onClick={() => navigateTo("settings", "import")}
                testid="library-pending-tile"
              />
            )}
            {kinds.map((k) => (
              <Tile key={k.kind} value={k.count} label={k.label} />
            ))}
            {stats && kinds.length === 0 && stats.pending_count === 0 && (
              <p className="col-span-full text-sm text-muted-foreground">Nothing filed yet.</p>
            )}
          </div>
        </DetailSection>
      </DetailBody>

      {open === "storage" && <AddStorageDialog library={lib} conns={conns ?? []} onClose={() => setOpen(null)} />}
      {open === "rescan" && <ReidentifyDialog library={lib} onStarted={setJobId} onClose={() => setOpen(null)} />}
      {open === "edit" && <EditLibraryDialog lib={lib} color={color} onClose={() => setOpen(null)} />}
      {open === "remove" && (
        <RemoveDialog
          title={`Remove ${lib.name}?`}
          testid="library-remove"
          onClose={() => setOpen(null)}
          remove={async () => {
            const r = await prismClient.deleteLibrary(lib.id);
            goBack();
            await Promise.all([
              qc.invalidateQueries({ queryKey: queryKeys.libraries() }),
              qc.invalidateQueries({ queryKey: queryKeys.admin.libraryStats() }),
              invalidateMediaHomes(qc, true),
            ]);
            toast(`${lib.name} removed: ${plural(r.items, "item")}`);
          }}
        >
          <p>
            Everything filed in this library leaves Prism, with its watch progress and playlist entries. The files in its storage
            stay where they are.
          </p>
        </RemoveDialog>
      )}
    </DetailFrame>
  );
}

/** A library with no picture: its icon on a gradient of its color (as on its card). */
function LibraryArt({ color }: { color: string }) {
  return (
    <div
      className="grid size-full place-items-center"
      style={{ background: `linear-gradient(150deg, color-mix(in oklab, ${color} 70%, #000), color-mix(in oklab, ${color} 22%, #000))` }}
    >
      <Library className="size-1/3" style={{ color: `color-mix(in oklab, ${color} 30%, #fff)` }} />
    </div>
  );
}

/** A big count over its label; with `onClick` it opens what it counts. */
function Tile({
  value,
  label,
  icon: Icon,
  className,
  onClick,
  testid,
}: {
  value: number;
  label: string;
  icon?: typeof Inbox;
  className?: string;
  onClick?: () => void;
  testid?: string;
}) {
  const Tag = onClick ? "button" : "div";
  return (
    <Tag
      type={onClick ? "button" : undefined}
      onClick={onClick}
      data-testid={testid}
      className={cn(
        "flex flex-col gap-1 rounded-xl bg-[color-mix(in_oklab,var(--color-foreground)_6%,transparent)] p-4 text-left",
        onClick && "transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_10%,transparent)]",
        className,
      )}
    >
      <span className="flex items-center gap-2 text-3xl font-semibold tabular-nums tracking-tight">
        {value.toLocaleString()}
        {Icon && <Icon className="size-5 opacity-70" />}
      </span>
      <span className="text-sm text-muted-foreground">{label}</span>
    </Tag>
  );
}

function EditLibraryDialog({ lib, color, onClose }: { lib: LibraryDto; color: string; onClose: () => void }) {
  const qc = useQueryClient();
  const [type, setType] = useState<ContentType>(lib.content_type);
  return (
    <AppearanceDialog
      title="Edit library"
      nameLabel="Name"
      initial={{ name: lib.name, picture: lib.image_artifact_id ?? null, color: lib.color ?? null }}
      preview={(p) => (
        <div
          className="grid size-20 shrink-0 place-items-center overflow-hidden rounded-xl ring-1 ring-white/10"
          style={{ background: `linear-gradient(150deg, color-mix(in oklab, ${p.color ?? color} 70%, #000), color-mix(in oklab, ${p.color ?? color} 25%, #000))` }}
        >
          {p.src ? <ArtworkImage src={p.src} alt="" className="size-full object-cover" /> : <Library className="size-8 text-white/80" />}
        </div>
      )}
      extra={
        <Field label="Content">
          <Select value={type} onChange={(e) => setType(e.target.value as ContentType)} data-testid="library-edit-type">
            {CONTENT_TYPES.map((t) => (
              <option key={t.value} value={t.value}>
                {t.label}
              </option>
            ))}
          </Select>
        </Field>
      }
      onSave={async (next) => {
        await prismClient.updateLibrary(lib.id, { name: next.name, content_type: type, image_artifact_id: next.picture, color: next.color });
        await Promise.all([qc.invalidateQueries({ queryKey: queryKeys.libraries() }), invalidateMediaHomes(qc)]);
      }}
      onClose={onClose}
    />
  );
}
