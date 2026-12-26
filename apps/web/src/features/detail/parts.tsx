import { useState, type ComponentType, type ReactNode } from "react";
import { Play, Shuffle } from "lucide-react";
import type { MediaItemSummaryDto, MissingEpisodeDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { ArtworkImage, ArtPlaceholder, List, ListRow, cn } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { resumeAtMs, resumeShare } from "../../lib/resume";
import { prismClient } from "../../lib/store";

export const artUrl = (id?: string | null) => (id ? prismClient.absoluteUrl(`/api/v1/artifacts/${id}`) : null);

/** Starts a video in the player overlay (App's `setActivePlayback`). */
export type PlayVideo = (item: { id: string; title: string; startPositionMs?: number }) => void;

/** "1h 52m", "48m". */
export function runtime(ms?: number | null): string | null {
  if (!ms || ms <= 0) return null;
  const mins = Math.round(ms / 60_000);
  if (mins < 1) return null;
  const h = Math.floor(mins / 60);
  return h > 0 ? `${h}h ${mins % 60}m` : `${mins}m`;
}

/** Partly watched or listened to (not finished, not untouched). */
export const inProgress = (item: MediaItemSummaryDto) => resumeAtMs(item) > 0;

/** Where "Play" should start: the one in progress, else the first unfinished, else the first. */
export function nextUp<T extends MediaItemSummaryDto>(items: T[] | undefined): T | undefined {
  if (!items || items.length === 0) return undefined;
  return items.find(inProgress) ?? items.find((i) => !i.progress?.completed) ?? items[0];
}

/** The hero's main button: a pill in the artwork's color. */
export function PlayButton({ label, onClick, testid = "detail-play-btn", icon: Icon = Play }: { label: string; onClick: () => void; testid?: string; icon?: ComponentType<{ className?: string }> }) {
  return (
    <button
      type="button"
      onClick={onClick}
      data-testid={testid}
      className="inline-flex h-12 items-center gap-2.5 rounded-full bg-primary pl-5 pr-6 text-sm font-semibold text-primary-foreground shadow-lg shadow-[color-mix(in_oklab,var(--accent)_35%,transparent)] transition hover:brightness-110 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-[0.98]"
    >
      <Icon className="h-5 w-5 fill-current" />
      {label}
    </button>
  );
}

/** A round glass button beside the play pill (shuffle, start over). */
export function HeroIconButton({ icon: Icon = Shuffle, label, onClick, testid }: { icon?: ComponentType<{ className?: string }>; label: string; onClick: () => void; testid?: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      data-testid={testid}
      className="inline-flex h-12 w-12 items-center justify-center rounded-full bg-[color-mix(in_oklab,var(--color-foreground)_12%,transparent)] transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_20%,transparent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-[0.97]"
    >
      <Icon className="h-5 w-5" />
    </button>
  );
}

/** The page body under the hero. */
export function DetailBody({ children }: { children: ReactNode }) {
  return (
    <div className="flex-1 space-y-10 px-4 pb-10 md:px-10">
      {children}
    </div>
  );
}

export function DetailSection({ title, action, children, testid }: { title: string; action?: ReactNode; children: ReactNode; testid?: string }) {
  return (
    <section className="space-y-4 prism-fade-in" data-testid={testid}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-xl font-semibold tracking-tight">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

/** Label/value facts ("Genres", "Released"), skipping empty ones. */
export function FactList({ facts }: { facts: [string, ReactNode | null | undefined][] }) {
  const shown = facts.filter(([, v]) => v != null && v !== "");
  if (shown.length === 0) return null;
  return (
    <dl className="grid gap-x-10 gap-y-5 sm:grid-cols-2 lg:grid-cols-3" data-testid="detail-facts">
      {shown.map(([label, value]) => (
        <div key={label} className="min-w-0">
          <dt className="text-xs font-medium uppercase tracking-wider text-muted-foreground">{label}</dt>
          <dd className="mt-1 text-sm">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Pill tabs (seasons). */
export function PillTabs<T extends string>({ items, value, onChange }: { items: { id: T; label: string; testid?: string }[]; value: T | null; onChange: (id: T) => void }) {
  return (
    <div role="tablist" className="-mx-1 flex gap-2 overflow-x-auto px-1 pb-1 [scrollbar-width:none]">
      {items.map((it) => (
        <button
          key={it.id}
          type="button"
          role="tab"
          aria-selected={it.id === value}
          onClick={() => onChange(it.id)}
          data-testid={it.testid}
          className={cn(
            "shrink-0 rounded-full px-4 py-1.5 text-sm font-medium transition",
            it.id === value
              ? "bg-foreground text-background"
              : "bg-[color-mix(in_oklab,var(--color-foreground)_8%,transparent)] text-muted-foreground hover:text-foreground hover:bg-[color-mix(in_oklab,var(--color-foreground)_14%,transparent)]",
          )}
        >
          {it.label}
        </button>
      ))}
    </div>
  );
}

/**
 * One episode as a row: a still (or the show's art) with a play mark and progress, then the words.
 * Episodes are told apart by their titles, so they are rows rather than artwork cards.
 */
export function EpisodeRow({
  episode,
  label,
  fallbackArt,
  square = false,
  onPlay,
  testid,
}: {
  episode: MediaItemSummaryDto;
  /** "Episode 3", a date. */
  label: ReactNode;
  fallbackArt?: string | null;
  /** Square thumbnail (audio podcasts) instead of a 16:9 still. */
  square?: boolean;
  onPlay: () => void;
  testid?: string;
}) {
  const [failed, setFailed] = useState(false);
  const art = artUrl(episode.backdrop_artifact_id ?? episode.poster_artifact_id) ?? fallbackArt ?? null;
  const pct = resumeShare(episode);
  return (
    <button
      type="button"
      onClick={onPlay}
      data-testid={testid}
      className="group flex w-full items-start gap-4 rounded-2xl p-2 text-left transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_6%,transparent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring md:gap-5"
    >
      <div className={cn("relative shrink-0 overflow-hidden rounded-xl bg-muted ring-1 ring-wash/5", square ? "aspect-square w-20 md:w-24" : "aspect-video w-36 sm:w-48 md:w-64")}>
        {art && !failed ? (
          <ArtworkImage src={art} alt="" loading="lazy" onError={() => setFailed(true)} className={cn("h-full w-full object-cover transition duration-500 group-hover:scale-105", !episode.backdrop_artifact_id && !episode.poster_artifact_id && "opacity-60")} />
        ) : (
          <ArtPlaceholder seed={episode.title} />
        )}
        <span className="absolute inset-0 flex items-center justify-center bg-black/30 opacity-0 transition-opacity duration-300 group-hover:opacity-100">
          <span className="flex h-10 w-10 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-xl">
            <Play className="ml-0.5 h-4 w-4 fill-current" />
          </span>
        </span>
        {pct > 0 && pct < 1 && (
          <span className="absolute inset-x-2 bottom-2 h-1 overflow-hidden rounded-full bg-white/25">
            <span className="block h-full rounded-full bg-primary" style={{ width: `${pct * 100}%` }} />
          </span>
        )}
      </div>
      <div className="min-w-0 flex-1 py-1">
        <div className="flex flex-wrap items-center gap-x-2 text-xs font-medium text-muted-foreground">
          <span>{label}</span>
          {runtime(episode.duration_ms) && <span>· {runtime(episode.duration_ms)}</span>}
          {episode.progress?.completed && <span>· Watched</span>}
        </div>
        <div className="mt-0.5 truncate font-semibold md:text-lg">{episode.title}</div>
        {episode.overview && <p className="mt-1 line-clamp-2 text-sm text-muted-foreground md:line-clamp-3">{episode.overview}</p>}
      </div>
    </button>
  );
}

/** "Mar 14, 2024" from `2024-03-14`. */
export function airDate(date?: string | null): string | null {
  if (!date) return null;
  const d = new Date(`${date}T00:00:00`);
  return Number.isNaN(d.getTime()) ? date : d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

/** An aired episode the library doesn't have, in line with the episodes it does. Not playable. */
export function MissingEpisodeRow({ episode, testid }: { episode: MissingEpisodeDto; testid?: string }) {
  return (
    <div data-testid={testid} className="flex w-full items-start gap-4 rounded-2xl p-2 md:gap-5">
      <div className="flex aspect-video w-36 shrink-0 items-center justify-center rounded-xl border border-dashed border-[color-mix(in_oklab,var(--color-foreground)_22%,transparent)] text-xs font-medium uppercase tracking-wider text-muted-foreground sm:w-48 md:w-64">
        Missing
      </div>
      <div className="min-w-0 flex-1 py-1 opacity-70">
        <div className="flex flex-wrap items-center gap-x-2 text-xs font-medium text-muted-foreground">
          <span>Episode {episode.episode_number}</span>
          {airDate(episode.air_date) && <span>· Aired {airDate(episode.air_date)}</span>}
        </div>
        <div className="mt-0.5 truncate font-semibold md:text-lg">{episode.title ?? `Episode ${episode.episode_number}`}</div>
      </div>
    </div>
  );
}

/** Numbered songs; the one playing now is highlighted. `artistOf` adds a per-song artist. */
export function TrackRows({
  tracks,
  onPlay,
  numbered = true,
  artistOf,
  testidPrefix,
  more,
}: {
  tracks: MediaItemSummaryDto[];
  onPlay: (index: number) => void;
  numbered?: boolean;
  artistOf?: (track: MediaItemSummaryDto) => string | null | undefined;
  testidPrefix: string;
  /** What loads the rest of a longer list, under the rows. */
  more?: ReactNode;
}) {
  const playingId = useAudioStore((s) => s.queue[s.currentIndex]?.id);
  return (
    <List className="prism-stagger">
      {tracks.map((track, idx) => {
        const now = track.id === playingId;
        return (
          <ListRow
            key={track.id}
            className="min-h-12"
            active={now}
            onClick={() => onPlay(idx)}
            title={
              <span className={cn("truncate font-normal", now && "font-medium text-tint-300")}>
                {numbered && <span className="mr-3 inline-block w-5 text-right tabular-nums text-muted-foreground">{idx + 1}</span>}
                {track.title}
              </span>
            }
            detail={artistOf?.(track) ?? undefined}
            data-testid={`${testidPrefix}-${track.title}`}
            trailing={track.duration_ms ? <span className="text-xs tabular-nums text-muted-foreground">{formatDurationMs(track.duration_ms)}</span> : undefined}
          />
        );
      })}
      {more}
    </List>
  );
}

/** Total length of a set of items, "48 min" / "2 hr 5 min". */
export function totalLength(items: MediaItemSummaryDto[] | undefined): string | null {
  const ms = (items ?? []).reduce((sum, t) => sum + (t.duration_ms ?? 0), 0);
  if (ms <= 0) return null;
  const mins = Math.round(ms / 60_000);
  if (mins < 1) return null;
  return mins >= 60 ? `${Math.floor(mins / 60)} hr ${mins % 60} min` : `${mins} min`;
}

/** "3 songs"; `more` when only the first `n` are loaded: "1000+ songs". */
export const plural = (n: number, word: string, more = false) => `${n}${more ? "+" : ""} ${word}${n === 1 && !more ? "" : "s"}`;
