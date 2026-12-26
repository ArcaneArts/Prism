import { useState } from "react";
import { ChevronRight, Film, Play, Tv } from "lucide-react";
import type { CreditDto, MediaFileDto, MediaItemDetailDto, MediaItemSummaryDto } from "@prism/api-client";
import { ArtworkImage, ArtPlaceholder, List, ListRow, PosterCard, cn } from "@prism/ui";
import { openCollection, openTitle } from "../../lib/detailStore";
import { formatBytes } from "../../lib/format";
import { useItemCollections } from "../../lib/queries";
import { resumeShare } from "../../lib/resume";
import { Row } from "../watch/shelves";
import { DetailSection, artUrl, runtime, type PlayVideo } from "./parts";

/**
 * "Part of <collection>": the other titles in each collection this one is in, in the
 * collection's order, with a link to the collection's page.
 */
export function PartOf({ item }: { item: MediaItemSummaryDto }) {
  const collections = useItemCollections(item.id).data ?? [];
  return (
    <>
      {collections.map(({ collection: c, items }) => {
        const others = items.filter((i) => i.id !== item.id);
        if (others.length === 0) return null;
        return (
          <Row
            key={c.id}
            title={`Part of ${c.name}`}
            testid={`part-of-${c.name}`}
            action={
              <button
                type="button"
                onClick={() => openCollection(c.id)}
                className="inline-flex items-center gap-0.5 rounded-full px-2.5 py-1 text-sm text-muted-foreground transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_10%,transparent)] hover:text-foreground"
                data-testid={`part-of-open-${c.name}`}
              >
                All {items.length} <ChevronRight className="size-4" />
              </button>
            }
          >
            {others.map((o) => (
              <PosterCard
                key={o.id}
                title={o.title}
                subtitle={o.year ?? undefined}
                art={artUrl(o.poster_artifact_id)}
                placeholderIcon={o.item_kind === "series" ? Tv : Film}
                progress={resumeShare(o)}
                playable={false}
                onClick={() => openTitle(o)}
                testid={`part-of-item-${o.title}`}
              />
            ))}
          </Row>
        );
      })}
    </>
  );
}

const CAST_ROLES = ["actor", "cast", "guest star"];
const CREW_ORDER = ["director", "writer", "screenplay", "story", "producer", "composer", "creator"];

/** Initials on a soft disc in a hue of the name. */
function Initials({ name }: { name: string }) {
  const hue = [...name].reduce((h, c) => (h * 31 + c.charCodeAt(0)) % 360, 7);
  const letters = name
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((w) => w[0]!.toUpperCase())
    .join("");
  return (
    <div
      className="grid size-16 shrink-0 place-items-center rounded-full text-lg font-semibold sm:size-20 sm:text-xl"
      style={{ background: `oklch(0.42 0.09 ${hue})`, color: `oklch(0.92 0.05 ${hue})` }}
      aria-hidden
    >
      {letters}
    </div>
  );
}

const roleLabel = (r: string) => r.charAt(0).toUpperCase() + r.slice(1).toLowerCase();

/** Cast as a row of people with their characters, then the crew grouped by job. */
export function CastAndCrew({ people }: { people: CreditDto[] }) {
  const cast = people.filter((p) => CAST_ROLES.includes(p.role.toLowerCase())).slice(0, 24);
  const crew = new Map<string, string[]>();
  for (const p of people) {
    const role = p.role.toLowerCase();
    if (CAST_ROLES.includes(role)) continue;
    const names = crew.get(role) ?? [];
    if (!names.includes(p.name)) names.push(p.name);
    crew.set(role, names);
  }
  const jobs = [...crew.entries()].sort(
    ([a], [b]) => (CREW_ORDER.indexOf(a) + 1 || 99) - (CREW_ORDER.indexOf(b) + 1 || 99) || a.localeCompare(b),
  );
  if (cast.length === 0 && jobs.length === 0) return null;
  return (
    <DetailSection title="Cast & crew" testid="detail-cast">
      {cast.length > 0 && (
        <div className="prism-stagger -mx-4 flex gap-4 overflow-x-auto px-4 pb-2 md:-mx-0 md:px-0 [scrollbar-width:thin]">
          {cast.map((p, i) => (
            <div key={`${p.name}-${i}`} className="flex w-20 shrink-0 flex-col items-center gap-2 text-center sm:w-24">
              <Initials name={p.name} />
              <div className="w-full min-w-0">
                <p className="truncate text-sm font-medium">{p.name}</p>
                {p.character_or_note && <p className="truncate text-xs text-muted-foreground">{p.character_or_note}</p>}
              </div>
            </div>
          ))}
        </div>
      )}
      {jobs.length > 0 && (
        <dl className={cn("grid gap-x-10 gap-y-4 sm:grid-cols-2 lg:grid-cols-3", cast.length > 0 && "pt-2")}>
          {jobs.map(([role, names]) => (
            <div key={role} className="min-w-0">
              <dt className="text-xs font-medium uppercase tracking-wider text-muted-foreground">{roleLabel(role)}</dt>
              <dd className="mt-1 text-sm">{names.join(", ")}</dd>
            </div>
          ))}
        </dl>
      )}
    </DetailSection>
  );
}

/** "4K · HEVC · HDR10 · 5.1 GB". */
function fileFacts(f: MediaFileDto): string {
  const res = f.height ? (f.height >= 2000 ? "4K" : `${f.height}p`) : null;
  return [res, f.video_codec?.toUpperCase(), f.hdr_format?.toUpperCase(), f.audio_codec?.toUpperCase(), formatBytes(f.size_bytes)]
    .filter(Boolean)
    .join(" · ");
}

/** A movie with more than one file to play: each version, as the player's picker names it. */
export function Versions({ detail }: { detail?: MediaItemDetailDto }) {
  const files = (detail?.files ?? []).filter((f) => f.role === "primary" || f.role === "version");
  if (files.length < 2) return null;
  return (
    <DetailSection title="Versions" testid="detail-versions">
      <List>
        {files.map((f) => (
          <ListRow
            key={f.id}
            icon={Film}
            title={f.version_label ?? f.filename}
            detail={fileFacts(f)}
            trailing={f.role === "primary" ? <span className="text-xs text-muted-foreground">Default</span> : undefined}
            data-testid={`detail-version-${f.version_label ?? f.filename}`}
          />
        ))}
      </List>
      <p className="text-xs text-muted-foreground">Switch versions from the player while it plays.</p>
    </DetailSection>
  );
}

/**
 * A movie's or show's bonus material (trailers, featurettes, deleted scenes…) as a row of wide
 * cards. Extras rarely have artwork of their own, so they wear the title's, dimmed.
 */
export function ExtrasRow({
  detail,
  fallbackArt,
  onPlayVideo,
  titlePrefix,
}: {
  detail?: MediaItemDetailDto;
  fallbackArt?: string | null;
  onPlayVideo: PlayVideo;
  /** The title the player shows before the extra's name. */
  titlePrefix: string;
}) {
  const extras = detail?.extras ?? [];
  if (extras.length === 0) return null;
  return (
    <DetailSection title="Extras" testid="title-extras">
      <div className="prism-stagger -mx-4 flex snap-x gap-4 overflow-x-auto px-4 pb-2 md:-mx-1 md:px-1 [scrollbar-width:thin]">
        {extras.map((x) => (
          <ExtraCard key={x.id} extra={x} fallbackArt={fallbackArt} onPlay={() => onPlayVideo({ id: x.id, title: `${titlePrefix} - ${x.title}`, startPositionMs: 0 })} />
        ))}
      </div>
    </DetailSection>
  );
}

function ExtraCard({ extra, fallbackArt, onPlay }: { extra: MediaItemSummaryDto; fallbackArt?: string | null; onPlay: () => void }) {
  const [failed, setFailed] = useState(false);
  const own = artUrl(extra.backdrop_artifact_id ?? extra.poster_artifact_id);
  const art = own ?? fallbackArt ?? null;
  const pct = resumeShare(extra);
  // A `Title-trailer` file is titled by its kind already.
  const kind = extra.subtitle && extra.subtitle.toLowerCase() !== extra.title.toLowerCase() ? extra.subtitle : null;
  return (
    <button
      type="button"
      onClick={onPlay}
      data-testid={`play-extra-${extra.title}`}
      className="group w-56 shrink-0 snap-start text-left focus-visible:outline-none sm:w-64"
    >
      <div className="relative aspect-video overflow-hidden rounded-xl bg-muted ring-1 ring-wash/5 transition group-focus-visible:ring-2 group-focus-visible:ring-ring">
        {art && !failed ? (
          <ArtworkImage src={art} alt="" loading="lazy" onError={() => setFailed(true)} className={cn("h-full w-full object-cover transition duration-500 group-hover:scale-105", !own && "opacity-45 saturate-50")} />
        ) : (
          <ArtPlaceholder seed={extra.title} />
        )}
        <span className="absolute inset-0 flex items-center justify-center">
          <span className="flex h-10 w-10 items-center justify-center rounded-full bg-black/45 text-white backdrop-blur-sm transition group-hover:scale-110 group-hover:bg-primary group-hover:text-primary-foreground">
            <Play className="ml-0.5 h-4 w-4 fill-current" />
          </span>
        </span>
        {runtime(extra.duration_ms) && (
          <span className="absolute bottom-2 right-2 rounded-md bg-black/60 px-1.5 py-0.5 text-[11px] font-medium text-white">{runtime(extra.duration_ms)}</span>
        )}
        {pct > 0 && pct < 1 && (
          <span className="absolute inset-x-2 bottom-1 h-1 overflow-hidden rounded-full bg-white/25">
            <span className="block h-full rounded-full bg-primary" style={{ width: `${pct * 100}%` }} />
          </span>
        )}
      </div>
      {kind && <div className="mt-2 text-[11px] font-semibold uppercase tracking-wider text-muted-foreground">{kind}</div>}
      <div className={cn("truncate text-sm font-medium", !kind && "mt-2")}>{extra.title}</div>
    </button>
  );
}
