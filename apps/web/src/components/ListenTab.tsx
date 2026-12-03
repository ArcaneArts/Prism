import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  BarChart3,
  BookHeadphones,
  Disc3,
  Headphones,
  ListMusic,
  ListPlus,
  Mic,
  Play,
  Plus,
  X,
} from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs, type AudioQueueItem } from "@prism/player";
import { Badge, Button, Card } from "@prism/ui";
import { useAudioStore } from "../lib/audioStore";
import { prismClient } from "../lib/store";
import { AddToPlaylistButton, PlaylistsView } from "./PlaylistsView";
import { StatsView } from "./StatsView";

type ListenSubView = "music" | "audiobooks" | "podcasts" | "playlists" | "stats" | "queue";

interface ListenTabProps {
  onGoPending: () => void;
}

function toQueueItem(item: MediaItemSummaryDto): AudioQueueItem {
  return {
    id: item.id,
    title: item.title,
    subtitle: item.subtitle,
    authorOrArtist: item.author_or_artist,
    itemKind: item.item_kind,
    posterArtifactId: item.poster_artifact_id,
    durationMs: item.duration_ms,
    startPositionMs: item.progress?.position_ms ?? 0,
  };
}

export function ListenTab({ onGoPending }: ListenTabProps) {
  const [subView, setSubView] = useState<ListenSubView>("music");
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | undefined>(undefined);
  const [selectedAlbum, setSelectedAlbum] = useState<MediaItemSummaryDto | null>(null);
  const [selectedAudiobook, setSelectedAudiobook] = useState<MediaItemSummaryDto | null>(null);

  const { queue, currentIndex, playQueue, enqueue, selectIndex } = useAudioStore();

  const libsQuery = useQuery({
    queryKey: ["libraries"],
    queryFn: () => prismClient.getLibraries(),
  });

  const homeQuery = useQuery({
    queryKey: ["listen-home", selectedLibraryId],
    queryFn: () => prismClient.getListenHome(selectedLibraryId),
  });

  const albumTracksQuery = useQuery({
    queryKey: ["item-children", selectedAlbum?.id],
    queryFn: () => prismClient.getItemChildren(selectedAlbum!.id),
    enabled: Boolean(selectedAlbum),
  });

  const audiobookDetailQuery = useQuery({
    queryKey: ["item-detail", selectedAudiobook?.id],
    queryFn: () => prismClient.getItemDetail(selectedAudiobook!.id),
    enabled: Boolean(selectedAudiobook),
  });

  const home = homeQuery.data;

  function artUrl(item: { poster_artifact_id?: string | null }): string | null {
    return item.poster_artifact_id
      ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.poster_artifact_id}`)
      : null;
  }

  return (
    <div className="space-y-6 pb-24" data-testid="listen-tab">
      {/* Sub-view & Library Filter Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-1.5">
          {(
            [
              { id: "music", label: "Music", icon: Disc3 },
              { id: "audiobooks", label: "Audiobooks", icon: BookHeadphones },
              { id: "podcasts", label: "Audio Podcasts", icon: Mic },
              { id: "playlists", label: "Playlists", icon: ListPlus },
              { id: "stats", label: "Stats", icon: BarChart3 },
              { id: "queue", label: `Queue (${queue.length})`, icon: ListMusic },
            ] as const
          ).map((sv) => {
            const Icon = sv.icon;
            return (
              <Button
                key={sv.id}
                size="sm"
                variant={subView === sv.id ? "default" : "outline"}
                onClick={() => setSubView(sv.id)}
                data-testid={`listen-sub-${sv.id}`}
              >
                <Icon className="h-4 w-4" />
                <span>{sv.label}</span>
              </Button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="sm"
            variant={!selectedLibraryId ? "secondary" : "ghost"}
            onClick={() => setSelectedLibraryId(undefined)}
          >
            All Libraries
          </Button>
          {libsQuery.data?.map((lib) => (
            <Button
              key={lib.id}
              size="sm"
              variant={selectedLibraryId === lib.id ? "secondary" : "ghost"}
              onClick={() => setSelectedLibraryId(lib.id)}
            >
              {lib.name}
            </Button>
          ))}
          {home && home.pending_count > 0 && (
            <Button size="sm" variant="outline" onClick={onGoPending}>
              {home.pending_count} Pending
            </Button>
          )}
        </div>
      </div>

      {/* Continue Listening Shelf */}
      {subView === "playlists" && <PlaylistsView />}
      {subView === "stats" && <StatsView />}

      {home && home.continue_listening.length > 0 && (subView === "music" || subView === "audiobooks" || subView === "podcasts") && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">Continue Listening</h2>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 gap-4">
            {home.continue_listening.map((item) => (
              <AudioCard
                key={item.id}
                item={item}
                coverUrl={artUrl(item)}
                onClick={() => playQueue([toQueueItem(item)], 0)}
              />
            ))}
          </div>
        </section>
      )}

      {/* MUSIC SUB-VIEW */}
      {subView === "music" && (
        <div className="space-y-6">
          {home && home.recent_albums.length > 0 && (
            <section className="space-y-3">
              <h2 className="text-lg font-semibold">Albums</h2>
              <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
                {home.recent_albums.map((album) => (
                  <AudioCard
                    key={album.id}
                    item={album}
                    coverUrl={artUrl(album)}
                    onClick={() => setSelectedAlbum(album)}
                  />
                ))}
              </div>
            </section>
          )}

          {home && home.recent_tracks.length > 0 ? (
            <section className="space-y-3">
              <div className="flex items-center justify-between">
                <h2 className="text-lg font-semibold">Tracks</h2>
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() =>
                    playQueue(
                      home.recent_tracks.map(toQueueItem),
                      0
                    )
                  }
                  data-testid="play-all-tracks-btn"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  Play All
                </Button>
              </div>
              <Card className="divide-y divide-border overflow-hidden">
                {home.recent_tracks.map((track, idx) => (
                  <div
                    key={track.id}
                    className="flex items-center justify-between px-4 py-2.5 hover:bg-zinc-900/70 transition-colors gap-3"
                    data-testid={`track-row-${track.title}`}
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-8 w-8 shrink-0"
                        onClick={() =>
                          playQueue(
                            home.recent_tracks.map(toQueueItem),
                            idx
                          )
                        }
                        data-testid={`play-track-${idx}`}
                      >
                        <Play className="h-4 w-4 fill-current" />
                      </Button>
                      <div className="min-w-0">
                        <div className="text-sm font-medium truncate">{track.title}</div>
                        <div className="text-xs text-muted-foreground truncate">
                          {track.author_or_artist ?? "Unknown Artist"}
                          {track.subtitle ? ` — ${track.subtitle}` : ""}
                        </div>
                      </div>
                    </div>
                    <div className="flex items-center gap-3 shrink-0">
                      {track.duration_ms ? (
                        <span className="text-xs text-muted-foreground tabular-nums">
                          {formatDurationMs(track.duration_ms)}
                        </span>
                      ) : null}
                      <AddToPlaylistButton item={track} />
                      <Button
                        size="icon"
                        variant="ghost"
                        className="h-8 w-8"
                        title="Add to queue"
                        onClick={() => enqueue(toQueueItem(track))}
                      >
                        <Plus className="h-4 w-4" />
                      </Button>
                    </div>
                  </div>
                ))}
              </Card>
            </section>
          ) : (
            <Card className="p-10 text-center space-y-2">
              <Headphones className="h-10 w-10 mx-auto text-muted-foreground" />
              <h3 className="text-base font-semibold">No music scanned yet</h3>
              <p className="text-sm text-muted-foreground">
                Attach a Music folder in Admin or upload FLAC/MP3/Opus files via Import All.
              </p>
            </Card>
          )}
        </div>
      )}

      {/* AUDIOBOOKS SUB-VIEW */}
      {subView === "audiobooks" && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">Audiobooks</h2>
          {home && home.recent_audiobooks.length > 0 ? (
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 gap-4">
              {home.recent_audiobooks.map((ab) => (
                <AudioCard
                  key={ab.id}
                  item={ab}
                  coverUrl={artUrl(ab)}
                  onClick={() => setSelectedAudiobook(ab)}
                />
              ))}
            </div>
          ) : (
            <Card className="p-10 text-center space-y-2">
              <BookHeadphones className="h-10 w-10 mx-auto text-muted-foreground" />
              <h3 className="text-base font-semibold">No audiobooks yet</h3>
              <p className="text-sm text-muted-foreground">
                Drop M4B or multi-file audiobook folders into a source — Prism merges chapters
                virtually without moving files.
              </p>
            </Card>
          )}
        </section>
      )}

      {/* AUDIO-ONLY PODCASTS SUB-VIEW */}
      {subView === "podcasts" && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">Owned Audio Podcasts</h2>
          {home && home.recent_audio_podcasts.length > 0 ? (
            <Card className="divide-y divide-border overflow-hidden">
              {home.recent_audio_podcasts.map((ep, idx) => (
                <div
                  key={ep.id}
                  className="flex items-center justify-between px-4 py-3 hover:bg-zinc-900/70 gap-3"
                >
                  <div className="flex items-center gap-3 min-w-0">
                    <Button
                      size="icon"
                      variant="secondary"
                      className="h-9 w-9 shrink-0"
                      onClick={() =>
                        playQueue(
                          home.recent_audio_podcasts.map(toQueueItem),
                          idx
                        )
                      }
                      data-testid={`play-podcast-${idx}`}
                    >
                      <Play className="h-4 w-4 fill-current" />
                    </Button>
                    <div className="min-w-0">
                      <div className="text-sm font-medium truncate">{ep.title}</div>
                      <div className="text-xs text-muted-foreground truncate">
                        {ep.author_or_artist ?? "Owned Podcast"}
                      </div>
                    </div>
                  </div>
                  {ep.duration_ms ? (
                    <Badge variant="outline">{formatDurationMs(ep.duration_ms)}</Badge>
                  ) : null}
                </div>
              ))}
            </Card>
          ) : (
            <Card className="p-10 text-center space-y-2">
              <Mic className="h-10 w-10 mx-auto text-muted-foreground" />
              <h3 className="text-base font-semibold">No audio podcasts stored yet</h3>
              <p className="text-sm text-muted-foreground">
                Audio-only podcast files appear here; video podcasts appear in Watch with
                minimize-to-audio support.
              </p>
            </Card>
          )}
        </section>
      )}

      {/* ACTIVE QUEUE SUB-VIEW */}
      {subView === "queue" && (
        <section className="space-y-3">
          <h2 className="text-lg font-semibold">Playback Queue</h2>
          {queue.length > 0 ? (
            <Card className="divide-y divide-border overflow-hidden">
              {queue.map((item, idx) => (
                <button
                  key={`${item.id}-${idx}`}
                  type="button"
                  onClick={() => selectIndex(idx)}
                  className={`w-full flex items-center justify-between px-4 py-2.5 text-left hover:bg-zinc-900/70 ${
                    idx === currentIndex ? "bg-violet-950/40 text-violet-200" : ""
                  }`}
                >
                  <div className="min-w-0">
                    <div className="text-sm font-medium truncate">
                      {idx === currentIndex ? "▶ " : `${idx + 1}. `}
                      {item.title}
                    </div>
                    {item.authorOrArtist && (
                      <div className="text-xs text-muted-foreground truncate">
                        {item.authorOrArtist}
                      </div>
                    )}
                  </div>
                  <Badge variant="outline">{item.itemKind}</Badge>
                </button>
              ))}
            </Card>
          ) : (
            <Card className="p-8 text-center text-sm text-muted-foreground">
              Queue is empty. Play any track, audiobook, or podcast to start listening.
            </Card>
          )}
        </section>
      )}

      {/* Album Tracklist Modal */}
      {selectedAlbum && (
        <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/80 p-4 backdrop-blur-sm">
          <Card className="w-full max-w-2xl max-h-[80vh] flex flex-col overflow-hidden bg-zinc-950 border-zinc-800">
            <div className="flex items-center justify-between border-b border-border p-4">
              <div>
                <h3 className="text-lg font-bold">{selectedAlbum.title}</h3>
                <p className="text-xs text-muted-foreground">
                  {selectedAlbum.author_or_artist ?? "Album"}
                  {selectedAlbum.year ? ` • ${selectedAlbum.year}` : ""}
                </p>
              </div>
              <div className="flex items-center gap-2">
                {albumTracksQuery.data && albumTracksQuery.data.length > 0 && (
                  <Button
                    size="sm"
                    onClick={() => {
                      playQueue(albumTracksQuery.data!.map(toQueueItem), 0);
                      setSelectedAlbum(null);
                    }}
                  >
                    <Play className="h-3.5 w-3.5 fill-current" />
                    Play Album
                  </Button>
                )}
                <Button variant="ghost" size="icon" onClick={() => setSelectedAlbum(null)}>
                  <X className="h-4 w-4" />
                </Button>
              </div>
            </div>
            <div className="overflow-y-auto divide-y divide-border">
              {albumTracksQuery.data?.map((track, idx) => (
                <button
                  key={track.id}
                  type="button"
                  onClick={() => {
                    playQueue(albumTracksQuery.data!.map(toQueueItem), idx);
                    setSelectedAlbum(null);
                  }}
                  className="w-full flex items-center justify-between px-4 py-2.5 text-left hover:bg-zinc-900"
                >
                  <span className="text-sm truncate">
                    {idx + 1}. {track.title}
                  </span>
                  {track.duration_ms ? (
                    <span className="text-xs text-muted-foreground">
                      {formatDurationMs(track.duration_ms)}
                    </span>
                  ) : null}
                </button>
              ))}
            </div>
          </Card>
        </div>
      )}

      {/* Audiobook Detail & Virtual Chapters Modal */}
      {selectedAudiobook && (
        <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/80 p-4 backdrop-blur-sm">
          <Card className="w-full max-w-2xl max-h-[80vh] flex flex-col overflow-hidden bg-zinc-950 border-zinc-800">
            <div className="flex items-center justify-between border-b border-border p-4">
              <div>
                <h3 className="text-lg font-bold">{selectedAudiobook.title}</h3>
                <p className="text-xs text-muted-foreground">
                  {selectedAudiobook.author_or_artist ?? "Audiobook"}
                  {selectedAudiobook.subtitle ? ` • Narrated by ${selectedAudiobook.subtitle}` : ""}
                </p>
              </div>
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  onClick={() => {
                    playQueue([toQueueItem(selectedAudiobook)], 0);
                    setSelectedAudiobook(null);
                  }}
                  data-testid="play-audiobook-btn"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  Listen
                </Button>
                <Button variant="ghost" size="icon" onClick={() => setSelectedAudiobook(null)}>
                  <X className="h-4 w-4" />
                </Button>
              </div>
            </div>
            <div className="p-4 space-y-3 overflow-y-auto">
              {audiobookDetailQuery.data?.summary.overview && (
                <p className="text-xs text-muted-foreground">
                  {audiobookDetailQuery.data.summary.overview}
                </p>
              )}
              <div className="space-y-1">
                <h4 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                  Chapters ({audiobookDetailQuery.data?.chapters?.length ?? 0})
                </h4>
                <div className="divide-y divide-border rounded-lg border border-border overflow-hidden">
                  {audiobookDetailQuery.data?.chapters?.map((ch) => (
                    <button
                      key={ch.id}
                      type="button"
                      onClick={() => {
                        playQueue(
                          [
                            {
                              ...toQueueItem(selectedAudiobook),
                              startPositionMs: ch.start_ms,
                            },
                          ],
                          0
                        );
                        setSelectedAudiobook(null);
                      }}
                      className="w-full flex items-center justify-between px-3 py-2 text-left text-sm hover:bg-zinc-900"
                    >
                      <span className="truncate">
                        {ch.chapter_index + 1}. {ch.title}
                      </span>
                      <span className="text-xs text-muted-foreground tabular-nums">
                        {formatDurationMs(ch.start_ms)}
                      </span>
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </Card>
        </div>
      )}
    </div>
  );
}

function AudioCard({
  item,
  coverUrl,
  onClick,
}: {
  item: MediaItemSummaryDto;
  coverUrl: string | null;
  onClick: () => void;
}) {
  const pct = item.progress ? Math.round(item.progress.percent_complete * 100) : 0;
  return (
    <button
      type="button"
      onClick={onClick}
      className="group text-left rounded-xl overflow-hidden border border-zinc-800/80 bg-zinc-950 hover:border-violet-500/60 transition-all"
      data-testid={`audio-card-${item.title}`}
    >
      <div className="aspect-square w-full bg-zinc-900 relative overflow-hidden flex items-center justify-center">
        {coverUrl ? (
          <img src={coverUrl} alt={item.title} className="h-full w-full object-cover" />
        ) : item.item_kind === "audiobook" ? (
          <BookHeadphones className="h-10 w-10 text-zinc-700" />
        ) : item.item_kind === "podcast_episode" ? (
          <Mic className="h-10 w-10 text-zinc-700" />
        ) : (
          <Disc3 className="h-10 w-10 text-zinc-700" />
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
        <div className="text-xs text-muted-foreground truncate mt-0.5">
          {item.author_or_artist ?? item.item_kind}
        </div>
      </div>
    </button>
  );
}
