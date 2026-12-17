import { useState } from "react";
import { BookOpen, Check, Film, History, Music } from "lucide-react";
import type { PlayHistoryEntryDto, UserActivityResponse } from "@prism/api-client";
import { Button, EmptyState, List, ListRow, Skeleton } from "@prism/ui";
import { openTitle } from "../../lib/detailStore";
import { DetailSection, artUrl } from "../detail/parts";
import { CoverThumb } from "../import/CoverThumb";
import { ago, duration, verbFor, count } from "./format";

const VIDEO = new Set(["movie", "episode", "extra", "unclassified_video"]);
const iconFor = (kind: string) => (VIDEO.has(kind) ? Film : kind === "ebook" || kind === "unclassified_ebook" ? BookOpen : Music);

/** Shown at first; "Show all" lists the rest. */
const FIRST = 8;

function Stat({ label, value, testid }: { label: string; value: string; testid: string }) {
  return (
    <div className="rounded-xl bg-[color-mix(in_oklab,var(--color-foreground)_6%,transparent)] px-4 py-3" data-testid={testid}>
      <div className="text-2xl font-semibold tabular-nums tracking-tight">{value}</div>
      <div className="text-xs text-muted-foreground">{label}</div>
    </div>
  );
}

function playDetail(h: PlayHistoryEntryDto): string {
  const amount = h.pages_read > 0 ? count(h.pages_read, "page") : h.played_ms > 0 ? duration(h.played_ms) : null;
  return [verbFor(h.item.item_kind, true), ago(h.started_at), amount].filter(Boolean).join(" · ");
}

/** The last 30 days in four numbers, then the plays themselves, newest first. */
export function ActivitySection({ activity, title = "Activity" }: { activity?: UserActivityResponse; title?: string }) {
  const [all, setAll] = useState(false);
  if (!activity) {
    return (
      <DetailSection title={title} testid="activity">
        <Skeleton className="h-20" />
      </DetailSection>
    );
  }
  const { stats, history } = activity;
  const shown = all ? history : history.slice(0, FIRST);

  return (
    <DetailSection title={title} testid="activity">
      <div className="prism-stagger grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Stat label="Plays · 30 days" value={stats.plays.toLocaleString()} testid="stat-plays" />
        <Stat label="Watched" value={duration(stats.watch_ms)} testid="stat-watched" />
        <Stat label="Listened" value={duration(stats.listen_ms)} testid="stat-listened" />
        <Stat label="Pages read" value={stats.pages_read.toLocaleString()} testid="stat-pages" />
      </div>
      {history.length === 0 ? (
        <EmptyState icon={History} title="Nothing played yet" className="py-8" />
      ) : (
        <>
          <List className="prism-stagger">
            {shown.map((h) => (
              <ListRow
                key={h.id}
                leading={<CoverThumb url={artUrl(h.item.poster_artifact_id)} icon={iconFor(h.item.item_kind)} />}
                title={
                  <>
                    <span className="truncate">{h.item.title}</span>
                    {h.completed && <Check className="size-3.5 shrink-0 text-muted-foreground" aria-label="Finished" />}
                  </>
                }
                detail={playDetail(h)}
                onClick={() => openTitle(h.item)}
                data-testid={`activity-${h.item.title}`}
              />
            ))}
          </List>
          {history.length > FIRST && (
            <Button size="sm" variant="ghost" onClick={() => setAll(!all)} data-testid="activity-more">
              {all ? "Show less" : `Show all ${history.length}`}
            </Button>
          )}
        </>
      )}
    </DetailSection>
  );
}
