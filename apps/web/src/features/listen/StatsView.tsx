import { useState, type ReactNode } from "react";
import { Clock, History } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { Card, EmptyState, List, ListRow, Select } from "@prism/ui";
import { useListeningStats, usePlayHistory } from "../../lib/queries";

type Range = "week" | "month" | "year" | "all";

function Stat({ label, value, testid, icon }: { label: string; value?: number; testid: string; icon?: ReactNode }) {
  return (
    <Card className="p-4">
      <div className="flex items-center gap-1 text-xs text-muted-foreground">
        {icon}
        {label}
      </div>
      <div className="text-2xl font-bold tabular-nums" data-testid={testid}>
        {value ?? "–"}
      </div>
    </Card>
  );
}

function Ranked({ title, rows, testid }: { title: string; rows: { label: string; play_count: number }[]; testid: string }) {
  if (rows.length === 0) return null;
  return (
    <Card className="space-y-1 p-4">
      <h3 className="text-sm font-medium">{title}</h3>
      <List>
        {rows.map((r, i) => (
          <ListRow
            key={`${r.label}-${i}`}
            className="min-h-10 py-1.5"
            data-testid={`${testid}-${i}`}
            title={
              <span className="truncate font-normal">
                <span className="mr-2 tabular-nums text-muted-foreground">{i + 1}</span>
                {r.label}
              </span>
            }
            trailing={<span className="text-xs text-muted-foreground tabular-nums">{r.play_count} plays</span>}
          />
        ))}
      </List>
    </Card>
  );
}

/** Listening stats (minutes, plays, top artists and tracks) and recent play history. */
export function StatsView() {
  const [range, setRange] = useState<Range>("month");
  const stats = useListeningStats(range).data;
  const history = usePlayHistory().data;

  return (
    <div className="space-y-4" data-testid="stats-view">
      <Select compact className="w-auto" value={range} onChange={(e) => setRange(e.target.value as Range)} data-testid="stats-range" aria-label="Range">
        <option value="week">Last 7 days</option>
        <option value="month">Last 30 days</option>
        <option value="year">Last year</option>
        <option value="all">All time</option>
      </Select>
      <div className="grid grid-cols-2 gap-3">
        <Stat label="Minutes listened" value={stats?.minutes_listened} testid="stats-minutes" icon={<Clock className="h-3 w-3" />} />
        <Stat label="Track plays" value={stats?.tracks_played} testid="stats-tracks-played" />
      </div>
      <div className="grid gap-3 empty:hidden md:grid-cols-2">
        <Ranked title="Top artists" rows={stats?.top_artists ?? []} testid="stats-top-artist" />
        <Ranked title="Top tracks" rows={stats?.top_tracks ?? []} testid="stats-top-track" />
      </div>
      {history && history.length === 0 && <EmptyState icon={History} title="Nothing played yet" />}
      {history && history.length > 0 && (
        <List title="Recently played">
          {history?.map((h) => (
            <ListRow
              key={h.id}
              className="min-h-11"
              data-testid={`history-entry-${h.item.title}`}
              title={<span className="truncate font-normal">{h.item.title}</span>}
              trailing={
                <span className="text-xs text-muted-foreground tabular-nums">
                  {formatDurationMs(h.played_ms)} · {new Date(h.started_at).toLocaleString()}
                </span>
              }
            />
          ))}
        </List>
      )}
    </div>
  );
}
