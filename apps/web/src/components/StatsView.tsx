import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { BarChart3, Clock, History } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { Card } from "@prism/ui";
import { prismClient } from "../lib/store";

type Range = "week" | "month" | "year" | "all";

/** Listening stats (minutes, plays, top artists / tracks) and recent play history. */
export function StatsView() {
  const [range, setRange] = useState<Range>("month");
  const statsQuery = useQuery({
    queryKey: ["listening-stats", range],
    queryFn: () => prismClient.getListeningStats(range),
  });
  const historyQuery = useQuery({
    queryKey: ["play-history"],
    queryFn: () => prismClient.listHistory("track,audiobook,podcast_episode", 30),
  });
  const stats = statsQuery.data;

  return (
    <div className="space-y-4" data-testid="stats-view">
      <div className="flex items-center gap-2">
        <h2 className="text-lg font-semibold flex items-center gap-2">
          <BarChart3 className="h-5 w-5" /> Listening stats
        </h2>
        <select
          className="ml-auto rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
          value={range}
          onChange={(e) => setRange(e.target.value as Range)}
          data-testid="stats-range"
        >
          <option value="week">Last 7 days</option>
          <option value="month">Last 30 days</option>
          <option value="year">Last year</option>
          <option value="all">All time</option>
        </select>
      </div>
      <div className="grid grid-cols-2 gap-3">
        <Card className="p-4">
          <div className="text-xs text-muted-foreground flex items-center gap-1">
            <Clock className="h-3 w-3" /> Minutes listened
          </div>
          <div className="text-2xl font-bold tabular-nums" data-testid="stats-minutes">
            {stats?.minutes_listened ?? "–"}
          </div>
        </Card>
        <Card className="p-4">
          <div className="text-xs text-muted-foreground">Track plays</div>
          <div className="text-2xl font-bold tabular-nums" data-testid="stats-tracks-played">
            {stats?.tracks_played ?? "–"}
          </div>
        </Card>
      </div>
      <div className="grid md:grid-cols-2 gap-3">
        <Card className="p-4 space-y-2">
          <div className="text-sm font-medium">Top artists</div>
          <ol className="text-sm space-y-1">
            {stats?.top_artists.map((a, i) => (
              <li key={a.label} data-testid={`stats-top-artist-${i}`}>
                {i + 1}. {a.label} <span className="text-xs text-muted-foreground">· {a.play_count} plays</span>
              </li>
            ))}
          </ol>
        </Card>
        <Card className="p-4 space-y-2">
          <div className="text-sm font-medium">Top tracks</div>
          <ol className="text-sm space-y-1">
            {stats?.top_tracks.map((t, i) => (
              <li key={`${t.label}-${i}`} data-testid={`stats-top-track-${i}`}>
                {i + 1}. {t.label} <span className="text-xs text-muted-foreground">· {t.play_count} plays</span>
              </li>
            ))}
          </ol>
        </Card>
      </div>
      <Card className="p-4 space-y-2">
        <div className="text-sm font-medium flex items-center gap-1">
          <History className="h-4 w-4" /> Recently played
        </div>
        <ul className="text-sm divide-y divide-border">
          {historyQuery.data?.map((h) => (
            <li key={h.id} className="flex justify-between py-1.5" data-testid={`history-entry-${h.item.title}`}>
              <span className="truncate">{h.item.title}</span>
              <span className="text-xs text-muted-foreground tabular-nums">
                {formatDurationMs(h.played_ms)} · {new Date(h.started_at).toLocaleString()}
              </span>
            </li>
          ))}
        </ul>
      </Card>
    </div>
  );
}
