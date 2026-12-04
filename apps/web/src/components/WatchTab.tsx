import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Clapperboard, Film, Mic, Play, Tv, Users, X } from "lucide-react";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import { Badge, Button, Card, Dialog, Field, Input } from "@prism/ui";
import { prismClient } from "../lib/store";
import { CollectionsRow } from "./CollectionsRow";
import { EmptyState, LibraryFilter } from "./LibraryFilter";
import { ActionButton, PageActions } from "./PageActions";
import { useRestrictions } from "./ProfileSwitcher";

interface WatchTabProps {
  section: string;
  onPlayItem: (item: {
    id: string;
    title: string;
    startPositionMs?: number;
    party?: WatchPartyRoomDto | null;
  }) => void;
  /** Absent on sub-profiles, which have no Import mode. */
  onGoPending?: () => void;
}

export function WatchTab({ section, onPlayItem, onGoPending }: WatchTabProps) {
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | undefined>(undefined);
  const [selectedSeries, setSelectedSeries] = useState<MediaItemSummaryDto | null>(null);
  const [inviteCode, setInviteCode] = useState("");
  const [joinError, setJoinError] = useState<string | null>(null);
  const [joining, setJoining] = useState(false);
  const [joinOpen, setJoinOpen] = useState(false);

  async function joinParty() {
    const code = inviteCode.trim();
    if (!code) return;
    setJoining(true);
    setJoinError(null);
    try {
      const room = await prismClient.joinWatchParty(code);
      setInviteCode("");
      setJoinOpen(false);
      onPlayItem({ id: room.item_id, title: room.item_title, party: room });
    } catch (err) {
      setJoinError(err instanceof Error ? err.message : "Could not join the watch party");
    } finally {
      setJoining(false);
    }
  }

  const homeQuery = useQuery({
    queryKey: ["watch-home", selectedLibraryId],
    queryFn: () => prismClient.getWatchHome(selectedLibraryId),
  });

  const seasonsQuery = useQuery({
    queryKey: ["item-children", selectedSeries?.id],
    queryFn: () => prismClient.getItemChildren(selectedSeries!.id),
    enabled: Boolean(selectedSeries),
  });

  const [selectedSeasonId, setSelectedSeasonId] = useState<string | null>(null);
  const effectiveSeasonId = selectedSeasonId ?? seasonsQuery.data?.[0]?.id ?? null;

  const episodesQuery = useQuery({
    queryKey: ["item-children", effectiveSeasonId],
    queryFn: () => prismClient.getItemChildren(effectiveSeasonId!),
    enabled: Boolean(effectiveSeasonId),
  });

  const home = homeQuery.data;
  const restrictions = useRestrictions();

  function posterUrl(item: MediaItemSummaryDto): string | null {
    return item.poster_artifact_id
      ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.poster_artifact_id}`)
      : null;
  }

  function backdropUrl(item: MediaItemSummaryDto): string | null {
    const id = item.backdrop_artifact_id ?? item.poster_artifact_id;
    return id ? prismClient.absoluteUrl(`/api/v1/artifacts/${id}`) : null;
  }

  const play = (item: MediaItemSummaryDto) =>
    onPlayItem({ id: item.id, title: item.title, startPositionMs: item.progress?.position_ms });
  const openSeries = (series: MediaItemSummaryDto) => {
    setSelectedSeasonId(null);
    setSelectedSeries(series);
  };
  const card = (item: MediaItemSummaryDto, onClick: () => void) => (
    <MediaPosterCard key={item.id} item={item} poster={posterUrl(item)} onClick={onClick} />
  );

  const movies = home?.recent_movies ?? [];
  const series = home?.recent_series ?? [];
  const videoPodcasts = home?.recent_video_podcasts ?? [];
  const hasCollections = (home?.collections?.length ?? 0) > 0;
  const collections = home && (
    <CollectionsRow
      collections={home.collections ?? []}
      movies={home.recent_movies}
      canEdit={restrictions.isSuccess && !restrictions.data.profile_id}
      onPlay={play}
      onOpenSeries={openSeries}
    />
  );

  return (
    <div className="space-y-8" data-testid="watch-tab">
      <PageActions>
        <ActionButton icon={Users} label="Join party" variant="outline" onClick={() => setJoinOpen(true)} data-testid="join-watch-party-open" />
      </PageActions>
      <Dialog
        open={joinOpen}
        onClose={() => setJoinOpen(false)}
        title="Join a watch party"
        onSubmit={() => void joinParty()}
        error={joinError}
        footer={
          <Button type="submit" size="sm" disabled={joining || !inviteCode.trim()} data-testid="join-watch-party-btn">
            {joining ? "Joining…" : "Join"}
          </Button>
        }
      >
        <Field label="Invite code">
          <Input
            className="font-mono uppercase tracking-widest"
            value={inviteCode}
            maxLength={12}
            autoComplete="off"
            onChange={(e) => setInviteCode(e.target.value)}
            data-testid="join-watch-party-input"
          />
        </Field>
      </Dialog>
      <div className="flex flex-wrap items-center gap-2 empty:hidden">
        <LibraryFilter value={selectedLibraryId} onChange={setSelectedLibraryId} />
        {onGoPending && home && home.pending_count > 0 && (
          <Button size="sm" variant="secondary" onClick={onGoPending}>
            {home.pending_count} pending
          </Button>
        )}
      </div>

      {section === "home" && (
        <>
          {home?.featured ? (
            <div className="relative overflow-hidden rounded-2xl border border-zinc-800 bg-zinc-900 min-h-[240px] md:min-h-[280px] flex items-end">
              {backdropUrl(home.featured) && (
                <img
                  src={backdropUrl(home.featured)!}
                  alt={home.featured.title}
                  className="absolute inset-0 h-full w-full object-cover opacity-35"
                />
              )}
              <div className="absolute inset-0 bg-gradient-to-t from-zinc-950 via-zinc-950/65 to-transparent" />
              <div className="relative z-10 p-5 md:p-8 max-w-2xl space-y-3">
                <div className="flex items-center gap-2">
                  {home.featured.year && <Badge variant="secondary">{home.featured.year}</Badge>}
                  {home.featured.rating_community && (
                    <Badge variant="outline">★ {home.featured.rating_community.toFixed(1)}</Badge>
                  )}
                </div>
                <h1 className="text-2xl md:text-4xl font-bold tracking-tight">{home.featured.title}</h1>
                {home.featured.overview && (
                  <p className="text-sm text-zinc-300 line-clamp-2 md:line-clamp-3">{home.featured.overview}</p>
                )}
                <div className="pt-1">
                  <Button
                    size="lg"
                    onClick={() =>
                      home.featured!.item_kind === "series" ? openSeries(home.featured!) : play(home.featured!)
                    }
                    data-testid="hero-play-btn"
                  >
                    <Play className="h-4 w-4 fill-current" />
                    {home.featured.item_kind === "series" ? "Episodes" : "Play"}
                  </Button>
                </div>
              </div>
            </div>
          ) : (
            home && <EmptyState icon={Film} title="Nothing to watch yet" />
          )}

          {home && home.continue_watching.length > 0 && (
            <Row title="Continue watching">{home.continue_watching.map((item) => card(item, () => play(item)))}</Row>
          )}
          {movies.length > 0 && <Row title="Movies">{movies.map((item) => card(item, () => play(item)))}</Row>}
          {hasCollections && collections}
          {series.length > 0 && <Row title="Shows">{series.map((item) => card(item, () => openSeries(item)))}</Row>}
          {videoPodcasts.length > 0 && (
            <Row title="Podcasts" testid="watch-video-podcasts-section">
              {videoPodcasts.map((item) => card(item, () => play(item)))}
            </Row>
          )}
        </>
      )}

      {section === "movies" && (
        <>
          {home && (movies.length > 0 ? <Grid>{movies.map((item) => card(item, () => play(item)))}</Grid> : <EmptyState icon={Clapperboard} title="No movies" />)}
          {(hasCollections || movies.length > 0) && collections}
        </>
      )}

      {section === "shows" &&
        home &&
        (series.length > 0 ? (
          <Grid>{series.map((item) => card(item, () => openSeries(item)))}</Grid>
        ) : (
          <EmptyState icon={Tv} title="No shows" />
        ))}

      {section === "podcasts" &&
        home &&
        (videoPodcasts.length > 0 ? (
          <Grid testid="watch-video-podcasts-section">{videoPodcasts.map((item) => card(item, () => play(item)))}</Grid>
        ) : (
          <EmptyState icon={Mic} title="No video podcasts" />
        ))}

      {selectedSeries && (
        <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/80 p-4 pt-[max(1rem,env(safe-area-inset-top))] pb-[max(1rem,env(safe-area-inset-bottom))] backdrop-blur-sm">
          <Card className="w-full max-w-3xl max-h-[85vh] flex flex-col overflow-hidden bg-zinc-950 border-zinc-800">
            <div className="flex items-center justify-between border-b border-border p-4">
              <div>
                <h3 className="text-lg font-bold">{selectedSeries.title}</h3>
                {selectedSeries.overview && (
                  <p className="text-xs text-muted-foreground line-clamp-2">
                    {selectedSeries.overview}
                  </p>
                )}
              </div>
              <Button variant="ghost" size="icon" onClick={() => setSelectedSeries(null)}>
                <X className="h-4 w-4" />
              </Button>
            </div>
            <div className="flex gap-2 p-3 border-b border-border overflow-x-auto">
              {seasonsQuery.data?.map((season) => (
                <Button
                  key={season.id}
                  size="sm"
                  variant={effectiveSeasonId === season.id ? "default" : "outline"}
                  onClick={() => setSelectedSeasonId(season.id)}
                  data-testid={`season-tab-${season.title}`}
                >
                  {season.title}
                </Button>
              ))}
            </div>
            <div className="flex-1 overflow-y-auto p-4 space-y-2">
              {episodesQuery.data?.map((ep) => (
                <div
                  key={ep.id}
                  className="flex items-center justify-between gap-3 rounded-lg border border-border bg-card p-3"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <Badge variant="secondary">
                        S{String(ep.season_number ?? 1).padStart(2, "0")}E
                        {String(ep.episode_number ?? 1).padStart(2, "0")}
                      </Badge>
                      <span className="font-medium text-sm truncate">{ep.title}</span>
                    </div>
                    {ep.overview && (
                      <p className="text-xs text-muted-foreground line-clamp-2 mt-1">
                        {ep.overview}
                      </p>
                    )}
                  </div>
                  <Button
                    size="sm"
                    onClick={() => {
                      setSelectedSeries(null);
                      onPlayItem({
                        id: ep.id,
                        title: `${selectedSeries.title} - ${ep.title}`,
                        startPositionMs: ep.progress?.position_ms,
                      });
                    }}
                    data-testid={`play-episode-S${String(ep.season_number ?? 1).padStart(2, "0")}E${String(ep.episode_number ?? 1).padStart(2, "0")}`}
                  >
                    <Play className="h-3.5 w-3.5 fill-current" /> Play
                  </Button>
                </div>
              ))}
            </div>
          </Card>
        </div>
      )}
    </div>
  );
}

/** One horizontally scrolling shelf of posters. */
function Row({ title, testid, children }: { title: string; testid?: string; children: ReactNode }) {
  return (
    <section className="space-y-3" data-testid={testid}>
      <h2 className="text-lg font-semibold">{title}</h2>
      <div className="-mx-3 flex snap-x gap-3 overflow-x-auto px-3 pb-2 md:mx-0 md:px-0 [&>*]:w-32 [&>*]:shrink-0 [&>*]:snap-start sm:[&>*]:w-40">
        {children}
      </div>
    </section>
  );
}

function Grid({ testid, children }: { testid?: string; children: ReactNode }) {
  return (
    <div
      className="grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6"
      data-testid={testid}
    >
      {children}
    </div>
  );
}

function MediaPosterCard({
  item,
  poster,
  onClick,
}: {
  item: MediaItemSummaryDto;
  poster: string | null;
  onClick: () => void;
}) {
  const pct = item.progress ? Math.round(item.progress.percent_complete * 100) : 0;
  return (
    <button
      type="button"
      onClick={onClick}
      data-testid={`media-card-${item.title}`}
      className="group text-left rounded-xl overflow-hidden border border-zinc-800 bg-zinc-900/70 hover:border-primary/70 hover:scale-[1.02] transition-all"
    >
      <div className="aspect-[2/3] w-full bg-zinc-900 relative overflow-hidden flex items-center justify-center">
        {poster ? (
          <img src={poster} alt={item.title} className="h-full w-full object-cover" />
        ) : item.item_kind === "series" ? (
          <Tv className="h-10 w-10 text-zinc-700" />
        ) : (
          <Film className="h-10 w-10 text-zinc-700" />
        )}
        <div className="absolute inset-0 bg-black/40 opacity-0 group-hover:opacity-100 transition-opacity flex items-center justify-center">
          <div className="h-11 w-11 rounded-full bg-primary text-primary-foreground flex items-center justify-center shadow-lg">
            <Play className="h-5 w-5 fill-current ml-0.5" />
          </div>
        </div>
        {pct > 0 && pct < 95 && (
          <div className="absolute bottom-0 inset-x-0 h-1 bg-zinc-800">
            <div className="h-full bg-primary" style={{ width: `${pct}%` }} />
          </div>
        )}
      </div>
      <div className="p-2.5">
        <div className="text-sm font-medium truncate">{item.title}</div>
        <div className="text-xs text-muted-foreground flex items-center justify-between mt-0.5">
          <span>{item.year ?? item.item_kind}</span>
          {item.rating_community && <span>★ {item.rating_community.toFixed(1)}</span>}
        </div>
      </div>
    </button>
  );
}
