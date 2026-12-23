import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookOpen,
  Check,
  CircleCheck,
  Clock,
  Disc3,
  Film,
  Folder,
  Hourglass,
  Library,
  Loader2,
  Mic,
  Music,
  Pause,
  RotateCcw,
  Tv,
  type LucideIcon,
} from "lucide-react";
import type { ActivityDto, ActivityJobDto } from "@prism/api-client";
import { ArtworkImage, Button, EmptyState, List, SectionHeader, Skeleton, cn, errorText, toast } from "@prism/ui";
import { useActivity } from "../../../lib/queries";
import { navigateTo } from "../../../lib/navigation";
import { prismClient } from "../../../lib/store";
import { artUrl } from "../../detail/parts";

/** How long a finished job stays in the list (with its check) before it fades out. */
const DONE_SHOWN_MS = 4000;
const DONE_FADE_MS = 600;
/** At most this many finished jobs at a time, newest first, so a burst doesn't bury the queue. */
const DONE_MAX = 5;

/**
 * The import activity: what the job queue is doing, job by job. Running jobs spin and show their
 * step and progress, queued ones say "Queued", waiting ones say what they wait on; finished jobs
 * get a check and fade out, failures stay with a retry. `libraryId` narrows it to one library;
 * `compact` is the library page's short version.
 */
export function ActivitySection({ libraryId, compact = false }: { libraryId?: string; compact?: boolean }) {
  const { data } = useActivity(libraryId);
  const rows = useFinishedFade(data);
  const failed = data?.recent.filter((j) => j.state === "failed") ?? [];
  const idle = data && rows.length === 0;
  const limit = compact ? 6 : Infinity;
  const shown = rows.slice(0, limit);
  const hidden = rows.length - shown.length + (data?.more_queued ?? 0);
  const groups = useMemo(() => (compact ? null : groupByLibrary(shown)), [compact, shown]);

  return (
    <section className={cn(compact ? "space-y-4 prism-fade-in" : "space-y-3")} data-testid={compact ? "library-activity" : "activity-section"}>
      {compact ? (
        // Matches the library page's other section headings.
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="text-xl font-semibold tracking-tight">Activity</h2>
          {data && <Summary data={data} />}
        </div>
      ) : (
        <SectionHeader title="Activity" action={data && <Summary data={data} />} />
      )}
      {!data ? (
        <Skeleton className="h-24" />
      ) : idle ? (
        compact ? (
          <p className="text-sm text-muted-foreground" data-testid="activity-idle">
            All caught up.
          </p>
        ) : (
          <EmptyState icon={CircleCheck} title="All caught up" className="py-8" testid="activity-idle">
            New files show up here while they're scanned, read and matched.
          </EmptyState>
        )
      ) : groups && groups.length > 1 ? (
        groups.map((g) => (
          <List key={g.name} title={g.name}>
            {g.rows.map((r) => (
              <ActivityRow key={r.job.id} row={r} />
            ))}
          </List>
        ))
      ) : (
        <List>
          {shown.map((r) => (
            <ActivityRow key={r.job.id} row={r} />
          ))}
        </List>
      )}
      {hidden > 0 && (
        <p className="text-xs text-muted-foreground" data-testid="activity-more">
          {compact ? (
            <button type="button" className="underline-offset-2 hover:underline" onClick={() => navigateTo("settings", "import")}>
              {hidden.toLocaleString()} more in Import
            </button>
          ) : (
            `${hidden.toLocaleString()} more queued`
          )}
        </p>
      )}
      {!compact && failed.length > 0 && <FailedList jobs={failed} />}
    </section>
  );
}

interface Row {
  job: ActivityJobDto;
  /** Set once a job is seen done: when the client first saw it so (fades out after). */
  doneAt?: number;
}

/**
 * The active jobs plus the ones that just finished, each kept for a moment with its check. The
 * time it finished is when this client first saw it done, so clock skew can't hide it.
 */
function useFinishedFade(data?: ActivityDto): Row[] {
  // null until the first load: jobs already finished then are not shown at all.
  const seen = useRef<Map<string, number> | null>(null);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!data) return;
    const t = Date.now();
    const done = data.recent.filter((j) => j.state === "done");
    if (seen.current === null) {
      seen.current = new Map(done.map((j) => [j.id, 0]));
    } else {
      for (const j of done) if (!seen.current.has(j.id)) seen.current.set(j.id, t);
    }
    setNow(t);
  }, [data]);

  const fading = (data?.recent ?? [])
    .filter((j) => {
      const at = j.state === "done" ? seen.current?.get(j.id) : undefined;
      return at !== undefined && at > 0 && now - at < DONE_SHOWN_MS + DONE_FADE_MS;
    })
    .slice(0, DONE_MAX);
  // Re-render while something is fading so it leaves on time.
  useEffect(() => {
    if (fading.length === 0) return;
    const id = window.setTimeout(() => setNow(Date.now()), 250);
    return () => window.clearTimeout(id);
  }, [fading.length, now]);

  return [
    ...(data?.jobs ?? []).map((job) => ({ job })),
    ...fading.map((job) => ({ job, doneAt: seen.current?.get(job.id) })),
  ];
}

function groupByLibrary(rows: Row[]): { name: string; rows: Row[] }[] {
  const groups = new Map<string, Row[]>();
  for (const r of rows) {
    const name = r.job.target?.library_name ?? "Other";
    groups.set(name, [...(groups.get(name) ?? []), r]);
  }
  return [...groups].map(([name, rows]) => ({ name, rows }));
}

function Summary({ data }: { data: ActivityDto }) {
  const s = data.summary;
  const parts: { n: number; label: string; className?: string; testid: string }[] = [
    { n: s.running, label: "running", className: "text-foreground", testid: "activity-running" },
    { n: s.queued, label: "queued", testid: "activity-queued" },
    { n: s.waiting, label: "waiting", testid: "activity-waiting" },
    { n: s.failed, label: "failed", className: "text-danger", testid: "activity-failed" },
  ];
  return (
    <div className="flex flex-wrap items-center justify-end gap-x-3 gap-y-1 text-xs text-muted-foreground">
      {s.paused && (
        <span className="inline-flex items-center gap-1 text-warn" data-testid="activity-paused">
          <Pause className="size-3" /> Paused
        </span>
      )}
      {parts
        .filter((p) => p.n > 0)
        .map((p) => (
          <span key={p.label} className={cn("tabular-nums", p.className)} data-testid={p.testid}>
            {p.n.toLocaleString()} {p.label}
          </span>
        ))}
    </div>
  );
}

const KIND_ICON: Partial<Record<string, LucideIcon>> = {
  movie: Film,
  episode: Tv,
  series: Tv,
  season: Tv,
  track: Music,
  album: Disc3,
  audiobook: BookOpen,
  ebook: BookOpen,
  podcast_show: Mic,
  podcast_episode: Mic,
  unclassified_video: Film,
  extra: Film,
  unclassified_audio: Music,
  unclassified_ebook: BookOpen,
};

function rowIcon(job: ActivityJobDto): LucideIcon {
  const kind = job.target?.item_kind;
  if (kind && KIND_ICON[kind]) return KIND_ICON[kind]!;
  if (job.job_type === "scan_source") return Folder;
  if (job.job_type === "reidentify_library") return Library;
  return Clock;
}

/** What a waiting job waits on, in a few words. */
export function waitText(job: ActivityJobDto): string {
  switch (job.waiting_on) {
    case "cloud_download":
      return "Waiting to download";
    case "provider":
      return `Waiting for ${job.wait_detail ?? "an online service"}`;
    case "same_file":
      return "Waiting for another job on this file";
    case "library_rescan":
      return "Waiting for the library rescan";
    case "other_jobs":
      return "Waiting for running jobs";
    case "retry":
      return `Retrying ${relativeTime(job.run_after)}`;
    case "paused":
      return "Paused";
    default:
      return "Waiting";
  }
}

function relativeTime(iso: string): string {
  const secs = Math.round((new Date(iso).getTime() - Date.now()) / 1000);
  if (secs <= 5) return "now";
  if (secs < 60) return `in ${secs}s`;
  const mins = Math.round(secs / 60);
  return mins < 60 ? `in ${mins} min` : `in ${Math.round(mins / 60)} h`;
}

function ActivityRow({ row }: { row: Row }) {
  const { job } = row;
  const done = row.doneAt !== undefined;
  const fading = done && Date.now() - row.doneAt! > DONE_SHOWN_MS;
  const name = job.target?.name ?? job.label;
  const detail = [job.target ? job.label : null, job.state === "running" ? job.step : null, job.target?.detail]
    .filter(Boolean)
    .join(" · ");
  const status = done ? "done" : job.state;
  return (
    <div
      className={cn(
        "prism-rise-in relative transition-opacity ease-out",
        fading ? "opacity-0" : "opacity-100",
      )}
      style={{ transitionDuration: `${DONE_FADE_MS}ms` }}
      data-testid={`activity-row-${status}`}
      data-job-id={job.id}
    >
      <div className="flex min-h-14 items-center gap-3 rounded-lg px-3 py-2">
        <Leading job={job} done={done} />
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium">{name}</div>
          <div className="truncate text-xs text-muted-foreground">{detail}</div>
        </div>
        <Status job={job} done={done} />
      </div>
      {job.state === "running" && !done && <ProgressLine pct={job.progress_pct ?? null} />}
    </div>
  );
}

/** Artwork when the job's item has some, else an icon for what it is; with the job's state on it. */
function Leading({ job, done }: { job: ActivityJobDto; done: boolean }) {
  const art = artUrl(job.target?.artwork_artifact_id);
  const Icon = rowIcon(job);
  return (
    <div className="relative size-10 shrink-0">
      {art ? (
        <ArtworkImage src={art} alt="" loading="lazy" className="size-10 rounded-md object-cover" />
      ) : (
        <div className="grid size-10 place-items-center rounded-full bg-tint-950 text-tint-300">
          <Icon className="h-[18px] w-[18px]" />
        </div>
      )}
      {(job.state === "running" || done) && (
        <span
          className={cn(
            "absolute -bottom-1 -right-1 grid size-[18px] place-items-center rounded-full ring-2 ring-background",
            done ? "bg-emerald-500 text-black" : "bg-tint-500 text-white",
          )}
        >
          {done ? <Check className="size-3" strokeWidth={3} /> : <Loader2 className="size-3 animate-spin" strokeWidth={3} />}
        </span>
      )}
    </div>
  );
}

function Status({ job, done }: { job: ActivityJobDto; done: boolean }) {
  if (done)
    return (
      <span className="inline-flex shrink-0 items-center gap-1.5 text-xs text-ok">
        <Check className="size-3.5" /> Done
      </span>
    );
  if (job.state === "running")
    return (
      <span className="inline-flex shrink-0 items-center gap-1.5 text-xs tabular-nums text-tint-200">
        <Loader2 className="size-3.5 animate-spin" />
        {job.progress_pct != null ? `${Math.round(job.progress_pct)}%` : "Working"}
      </span>
    );
  if (job.state === "waiting")
    return (
      <span
        className="inline-flex max-w-[45%] shrink-0 items-center gap-1.5 text-xs text-warn"
        title={job.waiting_on === "retry" ? (job.error_message ?? undefined) : undefined}
        data-testid="activity-wait"
      >
        <Hourglass className="size-3.5 shrink-0" />
        <span className="truncate">{waitText(job)}</span>
      </span>
    );
  return <span className="shrink-0 text-xs text-muted-foreground">Queued</span>;
}

/** A thin line under a running row: its progress, or a sweep when it keeps none. */
function ProgressLine({ pct }: { pct: number | null }) {
  return (
    <div className="pointer-events-none absolute inset-x-3 bottom-0.5 h-0.5 overflow-hidden rounded-full bg-[color-mix(in_oklab,var(--color-foreground)_8%,transparent)]">
      {pct != null ? (
        <div className="h-full rounded-full bg-tint-400 transition-[width] duration-500 ease-out" style={{ width: `${Math.max(2, pct)}%` }} />
      ) : (
        <div className="prism-activity-sweep h-full w-1/3 rounded-full bg-tint-400/80" />
      )}
    </div>
  );
}

function FailedList({ jobs }: { jobs: ActivityJobDto[] }) {
  const qc = useQueryClient();
  const [retrying, setRetrying] = useState<string | null>(null);
  async function retry(job: ActivityJobDto) {
    setRetrying(job.id);
    try {
      await prismClient.retryJob(job.id);
      await qc.invalidateQueries({ queryKey: ["admin-activity"] });
      toast(`Retrying ${job.target?.name ?? job.label}`);
    } catch (err) {
      toast(errorText(err), "error");
    }
    setRetrying(null);
  }
  return (
    <List title="Failed in the last hour" data-testid="activity-failed-list">
      {jobs.map((job) => (
        <div key={job.id} className="flex min-h-14 items-center gap-3 rounded-lg px-3 py-2" data-testid="activity-row-failed">
          <div className="grid size-10 shrink-0 place-items-center rounded-full bg-red-500/15 text-danger">
            <AlertTriangle className="h-[18px] w-[18px]" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-medium">{job.target?.name ?? job.label}</div>
            <div className="truncate text-xs text-danger/90" title={job.error_message ?? undefined}>
              {job.label} · {job.error_message ?? "Failed"}
            </div>
          </div>
          <Button size="sm" variant="ghost" disabled={retrying === job.id} onClick={() => void retry(job)} data-testid="activity-retry">
            <RotateCcw className="h-3.5 w-3.5" /> Retry
          </Button>
        </div>
      ))}
    </List>
  );
}
