import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { BookOpen, Disc3, Film, HardDrive, Headphones, Mic, MonitorPlay, Square, Tv, type LucideIcon } from "lucide-react";
import type { DashboardPlayDto, DashboardRange, NowPlayingDto, TopTitleDto, UsageShareDto } from "@prism/api-client";
import { Badge, EmptyState, Segmented, IconButton, List, ListRow, ProgressBar, SectionHeader, Skeleton, cn, errorText, toast } from "@prism/ui";
import { openTitle, openUser } from "../../../lib/detailStore";
import { formatBytes } from "../../../lib/format";
import { queryKeys, useDashboard, useLibraries, useLibraryStats, useNowPlaying } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { useViewerPref } from "../../../lib/viewerPrefs";
import { ago, count, duration, verbFor } from "../../account/format";
import { artUrl } from "../../detail/parts";
import { ActivitySection } from "../../import";
import { CoverThumb } from "../../import/CoverThumb";
import { ProfileAvatar } from "../../profiles";
import { ColumnChart, ShareBar } from "./ColumnChart";

const RANGES: { id: DashboardRange; label: string }[] = [
  { id: "24h", label: "24 hours" },
  { id: "7d", label: "7 days" },
  { id: "30d", label: "30 days" },
];

const clock = (ms: number) => {
  const s = Math.floor(ms / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
};
/** The placeholder icon for a title without artwork, by what it is. */
const KIND_ICON: Record<string, LucideIcon> = {
  episode: Tv,
  track: Disc3,
  album: Disc3,
  unclassified_audio: Disc3,
  audiobook: Headphones,
  podcast_episode: Mic,
  ebook: BookOpen,
  unclassified_ebook: BookOpen,
};
const kindIcon = (kind: string): LucideIcon => KIND_ICON[kind] ?? Film;
const READING = new Set(["ebook", "unclassified_ebook"]);
const mbps = (bps: number) => (bps >= 1_000_000 ? `${(bps / 1_000_000).toFixed(1)} Mbps` : `${Math.round(bps / 1000)} kbps`);
const hours = (ms: number) => (ms === 0 ? "0" : duration(ms));

/**
 * Admin → Dashboard: who's playing what right now, then traffic, plays, libraries and people,
 * the most played titles, recent plays, and the server's health, over 24 hours, 7 or 30 days.
 */
export function DashboardView() {
  const [prefs, setPrefs] = useViewerPref<{ range: DashboardRange }>("dashboard", { range: "7d" });
  const range = RANGES.some((r) => r.id === prefs.range) ? prefs.range : "7d";
  const setRange = (r: DashboardRange) => setPrefs({ range: r });
  const q = useDashboard(range);
  const d = q.data;

  return (
    <div className="space-y-10" data-testid="dashboard">
      <NowPlaying />

      <section className="space-y-5">
        <SectionHeader
          title="Usage"
          action={
            <Segmented options={RANGES.map((r) => ({ value: r.id, label: r.label, testid: `dashboard-range-${r.id}` }))} value={range} onChange={setRange} />
          }
        />
        {!d ? (
          <Skeleton className="h-64" />
        ) : (
          <div className={cn("space-y-8 transition-opacity", q.isPlaceholderData && "opacity-60")} data-range={d.range} data-testid="dashboard-usage">
            <div className="prism-stagger grid grid-cols-2 gap-3 lg:grid-cols-4">
              <Tile label="Plays" value={d.total_plays.toLocaleString()} testid="tile-plays" />
              <Tile label="Time played" value={duration(d.total_played_ms)} testid="tile-played" />
              <Tile label="Data served" value={formatBytes(d.traffic_bytes)} testid="tile-bytes" />
              <Tile
                label="Through the relay"
                value={formatBytes(d.relay_bytes)}
                hint={d.traffic_bytes > 0 ? `${Math.round((d.relay_bytes / d.traffic_bytes) * 100)}% of all` : undefined}
                testid="tile-relay"
              />
            </div>

            <div className="grid gap-8 lg:grid-cols-2">
              <ChartBlock title="Data served">
                <ColumnChart
                  testid="chart-traffic"
                  empty="Nothing served in this range."
                  label="Data served over time, local and through the relay"
                  columns={d.traffic.map((t) => ({ at: t.at, values: [t.bytes - t.relay_bytes, t.relay_bytes] }))}
                  series={[
                    { label: "Local", color: "var(--viz-1)" },
                    { label: "Relay", color: "var(--viz-2)" },
                  ]}
                  format={(v) => formatBytes(Math.round(v))}
                  tick={(at, long) => tickLabel(at, d.granularity, long)}
                />
              </ChartBlock>
              <ChartBlock title="Time played">
                <ColumnChart
                  testid="chart-plays"
                  empty="Nothing played in this range."
                  label="Time played over time"
                  columns={d.plays.map((p) => ({ at: p.at, values: [p.played_ms] }))}
                  series={[{ label: "Time played", color: "var(--viz-1)" }]}
                  format={(v) => hours(v)}
                  tick={(at, long) => tickLabel(at, d.granularity, long)}
                />
              </ChartBlock>
            </div>

            <div className="grid gap-8 lg:grid-cols-2">
              <Shares title="Libraries" plays={d.usage_by_library} traffic={d.traffic_by_library} testid="usage-libraries" />
              <Shares title="People" plays={d.usage_by_user} traffic={d.traffic_by_user} onOpen={openUser} testid="usage-people" />
            </div>

            <div className="grid gap-8 sm:grid-cols-2 xl:grid-cols-4">
              <TopList title="Movies" icon={Film} titles={d.top_movies} testid="top-movies" />
              <TopList title="Shows" icon={Tv} titles={d.top_shows} testid="top-shows" />
              <TopList title="Albums" icon={Disc3} titles={d.top_albums} testid="top-albums" />
              <TopList title="Books" icon={BookOpen} titles={d.top_books} testid="top-books" />
            </div>
          </div>
        )}
      </section>

      <RecentPlays plays={d?.recent} />
      <Health />
    </div>
  );
}

function tickLabel(at: string, granularity: string, long = false): string {
  const t = new Date(at);
  if (granularity === "hour") {
    const time = t.toLocaleTimeString(undefined, { hour: "numeric" });
    return long ? `${t.toLocaleDateString(undefined, { weekday: "short" })} ${time}` : time;
  }
  // Day buckets start at midnight UTC; read them as that day wherever the viewer is.
  return t.toLocaleDateString(
    undefined,
    long ? { weekday: "short", month: "short", day: "numeric", timeZone: "UTC" } : { month: "short", day: "numeric", timeZone: "UTC" },
  );
}

function Tile({ label, value, hint, testid }: { label: string; value: string; hint?: string; testid: string }) {
  return (
    <div className="rounded-xl bg-[color-mix(in_oklab,var(--color-foreground)_6%,transparent)] px-4 py-3" data-testid={testid}>
      <div className="text-2xl font-semibold tabular-nums tracking-tight" data-testid={`${testid}-value`}>
        {value}
      </div>
      <div className="text-xs text-muted-foreground">
        {label}
        {hint && <span> · {hint}</span>}
      </div>
    </div>
  );
}

function ChartBlock({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="min-w-0 space-y-3">
      <h3 className="text-sm font-medium text-muted-foreground">{title}</h3>
      {children}
    </div>
  );
}

// ---- Now playing -----------------------------------------------------------------------------

const DELIVERY: Record<string, string> = { direct: "Direct", s3_direct: "Direct from storage", transcode: "Transcode", unknown: "Playing" };
const MODE: Record<string, string> = { remux: "remux", audio: "audio", video: "video" };

function NowPlaying() {
  const qc = useQueryClient();
  const streams = useNowPlaying().data;
  const failures = streams?.filter((stream) => stream.state === "failed").length ?? 0;
  const active = (streams?.length ?? 0) - failures;
  const [stopping, setStopping] = useState<string | null>(null);
  const stop = async (s: NowPlayingDto) => {
    if (!s.transcode_session_id) return;
    setStopping(s.id);
    try {
      await prismClient.stopStream(s.transcode_session_id);
      await qc.invalidateQueries({ queryKey: queryKeys.admin.nowPlaying() });
      toast(`Stopped ${s.user.display_name}'s stream`);
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setStopping(null);
    }
  };

  return (
    <section className="space-y-3" data-testid="now-playing">
      <SectionHeader title={streams?.length ? `Now playing · ${active}${failures ? ` · ${failures} failed` : ""}` : "Now playing"} />
      {!streams ? (
        <Skeleton className="h-20" />
      ) : streams.length === 0 ? (
        <EmptyState icon={MonitorPlay} title="Nothing playing" className="py-8">
          Streams show up here as they start.
        </EmptyState>
      ) : (
        <List className="prism-stagger">
          {streams.map((s) => {
            const how = [
              s.delivery === "transcode" && s.transcode_mode ? `Transcode (${MODE[s.transcode_mode] ?? s.transcode_mode})` : DELIVERY[s.delivery] ?? s.delivery,
              s.bitrate_bps ? mbps(s.bitrate_bps) : null,
            ]
              .filter(Boolean)
              .join(" · ");
            return (
              <ListRow
                key={s.id}
                leading={<CoverThumb url={artUrl(s.item.poster_artifact_id)} icon={kindIcon(s.item.item_kind)} />}
                title={
                  <>
                    <span className="truncate">{s.item.title}</span>
                    {s.state === "paused" && <Badge variant="secondary">Paused</Badge>}
                    {s.state === "failed" && <Badge variant="warning">Failed</Badge>}
                    {s.via_relay && <Badge variant="secondary">Relay</Badge>}
                  </>
                }
                detail={
                  <span className="block space-y-1.5">
                    <span className="flex min-w-0 items-center gap-1.5">
                      <ProfileAvatar name={s.user.display_name} src={artUrl(s.user.avatar_artifact_id)} color={s.user.color} size="sm" />
                      <span className="truncate">
                        {[`${s.user.display_name}${s.profile_name ? ` as ${s.profile_name}` : ""}`, s.device_name].filter(Boolean).join(" · ")}
                      </span>
                    </span>
                    <span className="block whitespace-normal [overflow-wrap:anywhere]">
                      {how}
                      {s.decision_reason && <span className="block">{s.decision_reason}</span>}
                      {s.transcode_failure && <span className="block text-foreground">{s.transcode_failure}</span>}
                    </span>
                    <span className="flex items-center gap-2">
                      <ProgressBar value={s.percent_complete} className="h-1 flex-1" />
                      <span className="shrink-0 text-xs tabular-nums">
                        {READING.has(s.item.item_kind) ? (
                          // A book has no clock: show how far in it is.
                          `${Math.round(s.percent_complete * 100)}%`
                        ) : (
                          <>
                            {clock(s.duration_ms ? Math.min(s.position_ms, s.duration_ms) : s.position_ms)}
                            {s.duration_ms ? ` / ${clock(s.duration_ms)}` : ""}
                          </>
                        )}
                      </span>
                    </span>
                  </span>
                }
                data-testid={`now-playing-${s.item.title}`}
                data-delivery={s.delivery}
                trailing={
                  s.transcode_session_id && (
                    <IconButton
                      icon={Square}
                      label={`Stop ${s.user.display_name}'s stream`}
                      size="sm"
                      disabled={stopping === s.id}
                      onClick={() => void stop(s)}
                      data-testid={`stop-stream-${s.item.title}`}
                    />
                  )
                }
              />
            );
          })}
        </List>
      )}
    </section>
  );
}

// ---- Shares, tops and the feed -----------------------------------------------------------------

/** Time played per library or person, each with a bar for its share and the data it used. */
function Shares({
  title,
  plays,
  traffic,
  onOpen,
  testid,
}: {
  title: string;
  plays: UsageShareDto[];
  traffic: UsageShareDto[];
  onOpen?: (id: string) => void;
  testid: string;
}) {
  const bytes = new Map(traffic.map((t) => [t.id ?? "", t.bytes]));
  const rows = plays.length > 0 ? plays : traffic;
  const max = Math.max(0, ...rows.map((r) => (plays.length > 0 ? r.played_ms : r.bytes)));
  return (
    <div className="min-w-0 space-y-2" data-testid={testid}>
      <h3 className="text-sm font-medium text-muted-foreground">{title}</h3>
      {rows.length === 0 ? (
        <p className="py-2 text-sm text-muted-foreground">Nothing played in this range.</p>
      ) : (
        <List className="prism-stagger">
          {rows.map((r) => {
            const b = bytes.get(r.id ?? "") ?? r.bytes;
            return (
              <ListRow
                key={r.id ?? r.label}
                title={r.label}
                onClick={onOpen && r.id ? () => onOpen(r.id!) : undefined}
                detail={
                  <span className="block space-y-1.5">
                    <span className="block truncate">
                      {[plays.length > 0 && `${hours(r.played_ms)} · ${count(r.plays, "play")}`, b > 0 && formatBytes(b)].filter(Boolean).join(" · ")}
                    </span>
                    <ShareBar value={plays.length > 0 ? r.played_ms : r.bytes} max={max} />
                  </span>
                }
                data-testid={`${testid}-${r.label}`}
              />
            );
          })}
        </List>
      )}
    </div>
  );
}

function TopList({ title, icon, titles, testid }: { title: string; icon: LucideIcon; titles: TopTitleDto[]; testid: string }) {
  return (
    <div className="min-w-0 space-y-2" data-testid={testid}>
      <h3 className="text-sm font-medium text-muted-foreground">Top {title.toLowerCase()}</h3>
      {titles.length === 0 ? (
        <p className="py-2 text-sm text-muted-foreground">None yet.</p>
      ) : (
        <List>
          {titles.map((t, i) => (
            <ListRow
              key={t.item.id}
              leading={<CoverThumb url={artUrl(t.item.poster_artifact_id)} icon={icon} />}
              title={
                <>
                  <span className="w-4 shrink-0 text-xs tabular-nums text-muted-foreground">{i + 1}</span>
                  <span className="truncate">{t.item.title}</span>
                </>
              }
              detail={[count(t.plays, "play"), t.played_ms > 0 && hours(t.played_ms)].filter(Boolean).join(" · ")}
              onClick={() => openTitle(t.item)}
              data-testid={`${testid}-${t.item.title}`}
            />
          ))}
        </List>
      )}
    </div>
  );
}

function RecentPlays({ plays }: { plays?: DashboardPlayDto[] }) {
  return (
    <section className="space-y-3" data-testid="recent-plays">
      <SectionHeader title="Recent plays" />
      {!plays ? (
        <Skeleton className="h-32" />
      ) : plays.length === 0 ? (
        <p className="text-sm text-muted-foreground">Nothing played yet.</p>
      ) : (
        <List className="prism-stagger">
          {plays.map((p) => (
            <ListRow
              key={p.id}
              leading={<ProfileAvatar name={p.user.display_name} src={artUrl(p.user.avatar_artifact_id)} color={p.user.color} size="lg" />}
              title={
                <span className="truncate">
                  <span className="font-medium">{p.user.display_name}</span>
                  <span className="text-muted-foreground"> {verbFor(p.item.item_kind, true).toLowerCase()} </span>
                  {p.item.title}
                </span>
              }
              detail={[
                p.profile_name && `as ${p.profile_name}`,
                ago(p.started_at),
                p.pages_read > 0 ? count(p.pages_read, "page") : p.played_ms > 0 ? duration(p.played_ms) : null,
                p.completed && "finished",
              ]
                .filter(Boolean)
                .join(" · ")}
              onClick={() => openTitle(p.item)}
              data-testid={`recent-play-${p.item.title}`}
            />
          ))}
        </List>
      )}
    </section>
  );
}

// ---- Health -----------------------------------------------------------------------------------

/** Storage per library, then the import queue (jobs running, waiting and failed). */
function Health() {
  const stats = useLibraryStats().data;
  const libs = useLibraries().data;
  const total = Math.max(0, ...(stats ?? []).map((s) => s.total_bytes));
  return (
    <section className="space-y-6" data-testid="dashboard-health">
      <SectionHeader title="Health" />
      <div className="space-y-2">
        <h3 className="text-sm font-medium text-muted-foreground">Storage</h3>
        {!stats || !libs ? (
          <Skeleton className="h-16" />
        ) : (
          <List className="prism-stagger">
            {stats.map((s) => {
              const lib = libs.find((l) => l.id === s.library_id);
              return (
                <ListRow
                  key={s.library_id}
                  icon={HardDrive}
                  title={lib?.name ?? "Library"}
                  detail={
                    <span className="block space-y-1.5">
                      <span className="block truncate">
                        {[formatBytes(s.total_bytes), count(s.file_count, "file"), s.pending_count > 0 && `${s.pending_count} pending`]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                      <ShareBar value={s.total_bytes} max={total} />
                    </span>
                  }
                  data-testid={`storage-${lib?.name ?? s.library_id}`}
                />
              );
            })}
          </List>
        )}
      </div>
      <ActivitySection compact />
    </section>
  );
}
