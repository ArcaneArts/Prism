import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Film, Play, Tv, Users, X } from "lucide-react";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import { Badge, Button, Card, Input } from "@prism/ui";
import { prismClient } from "../lib/store";
import { CollectionsRow } from "./CollectionsRow";
import { useRestrictions } from "./ProfileSwitcher";

interface WatchTabProps {
  onPlayItem: (item: {
    id: string;
    title: string;
    startPositionMs?: number;
    party?: WatchPartyRoomDto | null;
  }) => void;
  onGoPending: () => void;
}

export function WatchTab({ onPlayItem, onGoPending }: WatchTabProps) {
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | undefined>(undefined);
  const [selectedSeries, setSelectedSeries] = useState<MediaItemSummaryDto | null>(null);
  const [inviteCode, setInviteCode] = useState("");
  const [joinError, setJoinError] = useState<string | null>(null);
  const [joining, setJoining] = useState(false);

  async function joinParty() {
    const code = inviteCode.trim();
    if (!code) return;
    setJoining(true);
    setJoinError(null);
    try {
      const room = await prismClient.joinWatchParty(code);
      setInviteCode("");
      onPlayItem({ id: room.item_id, title: room.item_title, party: room });
    } catch (err) {
      setJoinError(err instanceof Error ? err.message : "Could not join the watch party");
    } finally {
      setJoining(false);
    }
  }

  const libsQuery = useQuery({
    queryKey: ["libraries"],
    queryFn: () => prismClient.getLibraries(),
  });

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

  return (
    <div className="space-y-8" data-testid="watch-tab">
      {/* Library Filter Pills */}
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          variant={!selectedLibraryId ? "default" : "outline"}
          onClick={() => setSelectedLibraryId(undefined)}
        >
          All Libraries
        </Button>
        {libsQuery.data?.map((lib) => (
          <Button
            key={lib.id}
            size="sm"
            variant={selectedLibraryId === lib.id ? "default" : "outline"}
            onClick={() => setSelectedLibraryId(lib.id)}
          >
            {lib.name}
          </Button>
        ))}
        <form
          className="ml-auto flex items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void joinParty();
          }}
        >
          <Input
            className="h-8 w-36 font-mono uppercase"
            placeholder="Invite code"
            value={inviteCode}
            maxLength={12}
            onChange={(e) => setInviteCode(e.target.value)}
            data-testid="join-watch-party-input"
          />
          <Button size="sm" type="submit" variant="outline" disabled={joining} data-testid="join-watch-party-btn">
            <Users className="h-4 w-4" /> Join party
          </Button>
        </form>
        {joinError && (
          <span className="w-full text-right text-xs text-red-300" data-testid="join-watch-party-error">
            {joinError}
          </span>
        )}
        {home && home.pending_count > 0 && (
          <Button
            size="sm"
            variant="secondary"
            onClick={onGoPending}
          >
            {home.pending_count} Pending / Uncategorized
          </Button>
        )}
      </div>

      {/* Netflix-style Hero Spotlight */}
      {home?.featured ? (
        <div className="relative overflow-hidden rounded-2xl border border-zinc-800 bg-zinc-900 min-h-[280px] flex items-end">
          {backdropUrl(home.featured) && (
            <img
              src={backdropUrl(home.featured)!}
              alt={home.featured.title}
              className="absolute inset-0 h-full w-full object-cover opacity-35"
            />
          )}
          <div className="absolute inset-0 bg-gradient-to-t from-zinc-950 via-zinc-950/65 to-transparent" />
          <div className="relative z-10 p-6 md:p-8 max-w-2xl space-y-3">
            <div className="flex items-center gap-2">
              <Badge variant="default">Featured</Badge>
              {home.featured.year && <Badge variant="secondary">{home.featured.year}</Badge>}
              {home.featured.rating_community && (
                <Badge variant="outline">★ {home.featured.rating_community.toFixed(1)}</Badge>
              )}
            </div>
            <h1 className="text-3xl md:text-4xl font-bold tracking-tight">
              {home.featured.title}
            </h1>
            {home.featured.overview && (
              <p className="text-sm text-zinc-300 line-clamp-3">{home.featured.overview}</p>
            )}
            <div className="pt-1">
              <Button
                size="lg"
                onClick={() =>
                  home.featured!.item_kind === "series"
                    ? setSelectedSeries(home.featured!)
                    : onPlayItem({
                        id: home.featured!.id,
                        title: home.featured!.title,
                        startPositionMs: home.featured!.progress?.position_ms,
                      })
                }
                data-testid="hero-play-btn"
              >
                <Play className="h-4 w-4 fill-current" />
                {home.featured.item_kind === "series" ? "Browse Episodes" : "Play Now"}
              </Button>
            </div>
          </div>
        </div>
      ) : (
        <Card className="p-10 text-center space-y-3">
          <Film className="h-10 w-10 mx-auto text-muted-foreground" />
          <h2 className="text-lg font-semibold">Your Watch library is ready</h2>
          <p className="text-sm text-muted-foreground max-w-md mx-auto">
            Add a Local Folder or Encrypted S3 Source in Admin, or use Import All to identify and
            upload Movies & TV Shows.
          </p>
        </Card>
      )}

      {/* Continue Watching Swimlane */}
      {home && home.continue_watching.length > 0 && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">Continue Watching</h2>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 gap-4">
            {home.continue_watching.map((item) => (
              <MediaPosterCard
                key={item.id}
                item={item}
                poster={posterUrl(item)}
                onClick={() =>
                  onPlayItem({
                    id: item.id,
                    title: item.title,
                    startPositionMs: item.progress?.position_ms,
                  })
                }
              />
            ))}
          </div>
        </section>
      )}

      {/* Movies Swimlane */}
      {home && home.recent_movies.length > 0 && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">Movies</h2>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
            {home.recent_movies.map((item) => (
              <MediaPosterCard
                key={item.id}
                item={item}
                poster={posterUrl(item)}
                onClick={() =>
                  onPlayItem({
                    id: item.id,
                    title: item.title,
                    startPositionMs: item.progress?.position_ms,
                  })
                }
              />
            ))}
          </div>
        </section>
      )}

      {/* Collections / Box Sets */}
      {home && (
        <CollectionsRow
          collections={home.collections ?? []}
          movies={home.recent_movies}
          canEdit={restrictions.isSuccess && !restrictions.data.profile_id}
          onPlay={(item) =>
            onPlayItem({ id: item.id, title: item.title, startPositionMs: item.progress?.position_ms })
          }
          onOpenSeries={(item) => {
            setSelectedSeasonId(null);
            setSelectedSeries(item);
          }}
        />
      )}

      {/* TV Shows Swimlane */}
      {home && home.recent_series.length > 0 && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">TV Shows</h2>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
            {home.recent_series.map((series) => (
              <MediaPosterCard
                key={series.id}
                item={series}
                poster={posterUrl(series)}
                onClick={() => {
                  setSelectedSeasonId(null);
                  setSelectedSeries(series);
                }}
              />
            ))}
          </div>
        </section>
      )}

      {/* Video Podcasts Swimlane (Owned media — minimize to background audio supported!) */}
      {home && home.recent_video_podcasts && home.recent_video_podcasts.length > 0 && (
        <section className="space-y-3" data-testid="watch-video-podcasts-section">
          <h2 className="text-lg font-semibold">Video Podcasts</h2>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
            {home.recent_video_podcasts.map((pod) => (
              <MediaPosterCard
                key={pod.id}
                item={pod}
                poster={posterUrl(pod)}
                onClick={() =>
                  onPlayItem({
                    id: pod.id,
                    title: pod.title,
                    startPositionMs: pod.progress?.position_ms,
                  })
                }
              />
            ))}
          </div>
        </section>
      )}

      {/* Series Season/Episode Drawer Modal */}
      {selectedSeries && (
        <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/80 p-4 backdrop-blur-sm">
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
