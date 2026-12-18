import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Check, Loader2 } from "lucide-react";
import type { LibraryDto, LibraryStatsDto } from "@prism/api-client";
import { Button, Card, Field, Input, Select, cn } from "@prism/ui";
import { AmbientWaves } from "../../effects";
import { useMediaQuery } from "../../lib/navigation";
import { queryKeys, useActivity, useLibraryStats, useProviderSettings } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { CONTENT_TYPES, useSubmit, type ContentType } from "../admin/shared";
import { STORAGE_QUERIES } from "../admin/storage/AddStorageDialog";
import { StorageFields, addStorage, useStorageDraft } from "../admin/storage/storageForm";

type ItemKind = LibraryStatsDto["items"][number]["item_kind"];
type Step = "metadata" | "media" | "scan";
const STEPS: { id: Step; label: string }[] = [
  { id: "metadata", label: "Metadata" },
  { id: "media", label: "Your media" },
  { id: "scan", label: "First scan" },
];

/** What the first scan's counts call each kind of title (episodes, seasons and the like aren't counted). */
const KIND_LABELS: Partial<Record<ItemKind, [string, string]>> = {
  movie: ["movie", "movies"],
  series: ["show", "shows"],
  album: ["album", "albums"],
  track: ["song", "songs"],
  audiobook: ["audiobook", "audiobooks"],
  podcast_show: ["podcast", "podcasts"],
  ebook: ["book", "books"],
};

/**
 * The owner's first steps on an empty server: an optional TMDB key (first, so the first scan
 * already uses it), a library with its storage, then the first scan's progress. Shown in place of
 * the app until it's finished or skipped (see `useFirstRunSetup`).
 */
export function FirstRunSetup({ onDone }: { onDone: () => void }) {
  const [step, setStep] = useState<Step>("metadata");
  const [library, setLibrary] = useState<LibraryDto | null>(null);
  const narrow = useMediaQuery("(max-width: 640px)");

  return (
    <div
      className="relative flex min-h-dvh items-center justify-center overflow-hidden bg-background px-4 pb-[max(1rem,env(safe-area-inset-bottom))] pt-[max(1rem,var(--app-inset-top))]"
      data-testid="first-run-setup"
      data-step={step}
    >
      <AmbientWaves opacity={0.45} speed={0.3} scale={narrow ? 3.2 : 2.2} rotation={narrow ? 90 : 0} />
      <Card className="relative w-full max-w-lg space-y-6 border-wash/[0.06] bg-card/80 p-6 shadow-2xl backdrop-blur-xl sm:p-8">
        <ol className="flex items-center gap-2 text-xs font-medium" aria-label="Setup steps">
          {STEPS.map((s, i) => {
            const at = STEPS.findIndex((x) => x.id === step);
            const done = i < at;
            return (
              <li key={s.id} className="flex flex-1 items-center gap-2" aria-current={s.id === step ? "step" : undefined}>
                <span
                  className={cn(
                    "grid size-6 shrink-0 place-items-center rounded-full text-[11px] tabular-nums",
                    s.id === step ? "bg-primary text-primary-foreground" : done ? "bg-primary/20 text-tint-300" : "bg-muted text-muted-foreground",
                  )}
                >
                  {done ? <Check className="size-3.5" /> : i + 1}
                </span>
                <span className={cn("truncate", s.id === step ? "text-foreground" : "text-muted-foreground")}>{s.label}</span>
              </li>
            );
          })}
        </ol>

        {step === "metadata" && <MetadataStep onNext={() => setStep("media")} onSkip={onDone} />}
        {step === "media" && (
          <MediaStep
            onAdded={(lib) => {
              setLibrary(lib);
              setStep("scan");
            }}
            onSkip={onDone}
          />
        )}
        {step === "scan" && library && <ScanStep library={library} onDone={onDone} />}
      </Card>
    </div>
  );
}

function StepHeading({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="space-y-2">
      <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
      {children && <div className="space-y-2 text-sm leading-relaxed text-muted-foreground">{children}</div>}
    </div>
  );
}

function MetadataStep({ onNext, onSkip }: { onNext: () => void; onSkip: () => void }) {
  const qc = useQueryClient();
  const providers = useProviderSettings().data;
  const [key, setKey] = useState("");
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.updateProviderSettings({ tmdb_configured: true, tmdb_api_key: key.trim() });
    await qc.invalidateQueries({ queryKey: queryKeys.admin.providers() });
    onNext();
  });
  const configured = Boolean(providers?.tmdb_configured);

  return (
    <form
      className="space-y-5"
      onSubmit={(e) => {
        e.preventDefault();
        if (configured) onNext();
        else void submit();
      }}
      data-testid="setup-metadata"
    >
      <StepHeading title="Welcome to Prism">
        <p>
          Prism names your media and finds its artwork online. Shows, music, books, audiobooks and podcasts need no
          account.
        </p>
        <p>
          Movies need a free TMDB key for their posters, summaries and cast. Without one, a movie keeps the title and
          year from its file name until you add a key and rescan.
        </p>
      </StepHeading>
      {configured ? (
        <p className="flex items-center gap-2 text-sm font-medium" data-testid="setup-tmdb-configured">
          <Check className="size-4 text-tint-300" /> A TMDB key is already set.
        </p>
      ) : (
        <Field label="TMDB API key or read access token (optional)" hint="themoviedb.org › Settings › API">
          <Input type="password" value={key} onChange={(e) => setKey(e.target.value)} autoComplete="off" data-testid="setup-tmdb-key" />
        </Field>
      )}
      {error && <p className="text-sm text-danger" role="alert">{error}</p>}
      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:items-center sm:justify-between">
        <Button type="button" variant="ghost" size="sm" onClick={onSkip} className="self-start sm:self-auto" data-testid="setup-skip">
          Set up later
        </Button>
        <div className="flex justify-end gap-2">
          {!configured && (
            <Button type="button" variant="outline" onClick={onNext} data-testid="setup-tmdb-skip">
              Skip
            </Button>
          )}
          <Button type="submit" disabled={busy || (!configured && !key.trim())} data-testid="setup-tmdb-save">
            {configured ? "Continue" : busy ? "Saving…" : "Save and continue"}
          </Button>
        </div>
      </div>
    </form>
  );
}

function MediaStep({ onAdded, onSkip }: { onAdded: (library: LibraryDto) => void; onSkip: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [type, setType] = useState<ContentType>("mixed");
  const [draft, setDraft] = useStorageDraft([]);
  const { busy, error, submit } = useSubmit(async () => {
    const library = await prismClient.createLibrary({
      name: name.trim() || "Media",
      content_type: type,
      description: null,
      default_upload_source_id: null,
      default_upload_subpath: null,
      sources: [],
    });
    await addStorage(library, draft);
    await Promise.all(STORAGE_QUERIES.map((queryKey) => qc.invalidateQueries({ queryKey })));
    onAdded(library);
  });

  return (
    <form
      className="space-y-4"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      data-testid="setup-media"
    >
      <StepHeading title="Add your media">
        <p>A library is a shelf of media from one or more places: a folder on this server, or an S3 bucket.</p>
      </StepHeading>
      <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_10rem]">
        <Field label="Library name">
          <Input placeholder="Media" value={name} onChange={(e) => setName(e.target.value)} data-testid="setup-library-name" />
        </Field>
        <Field label="What's in it">
          <Select value={type} onChange={(e) => setType(e.target.value as ContentType)} data-testid="setup-library-type">
            {CONTENT_TYPES.map((t) => (
              <option key={t.value} value={t.value}>
                {t.label}
              </option>
            ))}
          </Select>
        </Field>
      </div>
      <StorageFields draft={draft} onChange={setDraft} conns={[]} />
      {error && <p className="text-sm text-danger" role="alert" data-testid="setup-media-error">{error}</p>}
      <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
        <Button type="button" variant="ghost" size="sm" onClick={onSkip}>
          Set up later
        </Button>
        <Button type="submit" disabled={busy || !draft.root.trim()} data-testid="setup-add-library">
          {busy ? "Adding…" : "Add library"}
        </Button>
      </div>
    </form>
  );
}

function Count({ value, label, testid }: { value: number | null; label: string; testid: string }) {
  return (
    <div className="rounded-xl bg-muted/60 px-3 py-2.5">
      <div className="text-2xl font-semibold tabular-nums" data-testid={testid}>
        {value ?? "–"}
      </div>
      <div className="text-xs text-muted-foreground">{label}</div>
    </div>
  );
}

function ScanStep({ library, onDone }: { library: LibraryDto; onDone: () => void }) {
  const stats = useLibraryStats(2000).data?.find((s) => s.library_id === library.id);
  const activity = useActivity(library.id).data;
  const summary = activity?.summary;
  // A lookup that failed (a service down) tries again minutes later; the scan doesn't wait for it.
  const retrying = activity?.jobs.filter((j) => j.state === "waiting" && j.waiting_on === "retry").length ?? 0;
  const working = summary ? summary.running + summary.queued + summary.waiting - retrying > 0 : true;
  const files = stats?.file_count ?? null;
  // Done once nothing is left to do now and the scan has listed the files (or found none).
  const done = Boolean(summary) && !working && stats !== undefined;
  const counted = new Map((stats?.items ?? []).map((c) => [c.item_kind, c.count]));
  const titles = (Object.entries(KIND_LABELS) as [ItemKind, [string, string]][])
    .map(([kind, label]) => ({ count: counted.get(kind) ?? 0, label }))
    .filter((c) => c.count > 0)
    .map((c) => `${c.count} ${c.label[c.count === 1 ? 0 : 1]}`);
  const now = activity?.jobs.find((j) => j.state === "running");

  return (
    <div className="space-y-5" data-testid="setup-scan" data-done={done}>
      <StepHeading title={done ? (files === 0 ? "Nothing found yet" : "Your library is ready") : "Looking through your files"}>
        {done ? (
          files === 0 ? (
            <p>
              {library.name} has no media in that place yet. Add files there, or more storage from Admin › Libraries, and
              Prism picks them up.
            </p>
          ) : (
            <p data-testid="setup-titles">{titles.length > 0 ? `${library.name} has ${titles.join(", ")}.` : `${library.name} is filed.`}</p>
          )
        ) : (
          <p>
            Prism finds each file, reads it and matches it online. It keeps going in the background, so you can start
            now.
          </p>
        )}
      </StepHeading>
      <div className="grid grid-cols-3 gap-2">
        <Count value={files} label="Files found" testid="setup-files" />
        <Count value={stats ? stats.items.reduce((n, c) => n + (KIND_LABELS[c.item_kind] ? c.count : 0), 0) : null} label="Titles" testid="setup-title-count" />
        <Count value={stats?.pending_count ?? null} label="Need a look" testid="setup-pending" />
      </div>
      <p className="flex min-h-5 items-center gap-2 text-sm text-muted-foreground" data-testid="setup-activity">
        {done ? (
          <>
            <Check className="size-4 text-tint-300" /> Done
            {stats && stats.pending_count > 0 ? `. ${stats.pending_count} waiting in Settings › Import.` : ""}
            {retrying > 0 ? ` ${retrying} online ${retrying === 1 ? "lookup" : "lookups"} will try again later.` : ""}
          </>
        ) : (
          <>
            <Loader2 className="size-4 animate-spin" />
            <span className="truncate">
              {now ? `${now.label}${now.target ? ` ${now.target.name}` : ""}` : "Starting"}
              {summary && summary.queued + summary.waiting > 0 ? ` · ${summary.queued + summary.waiting} more in line` : ""}
            </span>
          </>
        )}
      </p>
      <div className="flex justify-end">
        <Button onClick={onDone} data-testid="setup-done">
          Open Prism
        </Button>
      </div>
    </div>
  );
}
