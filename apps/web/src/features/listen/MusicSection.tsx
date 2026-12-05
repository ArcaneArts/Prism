import { Headphones, Play, Plus } from "lucide-react";
import type { ArtistSummaryDto, ListenHomeResponse, MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Button, EmptyState, IconButton, List, ListAvatarButton, ListRow, Progressive, Rail, SectionHeader } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { AddToPlaylistButton } from "./playlists";
import { playChildrenOf, toQueueItem } from "./audio";
import { AudioCard } from "./AudioCard";
import { ArtistsShelf } from "./MusicShelves";

/** Songs as rows with Play all; a row's play button plays the list from that song. */
export function TrackList({ tracks, title = "Tracks" }: { tracks: MediaItemSummaryDto[]; title?: string }) {
  const { playQueue, enqueue } = useAudioStore();
  if (tracks.length === 0) return null;
  return (
    <section className="space-y-2">
      <SectionHeader
        title={title}
        action={
          <Button size="sm" variant="secondary" onClick={() => playQueue(tracks.map(toQueueItem), 0)} data-testid="play-all-tracks-btn">
            <Play className="h-3.5 w-3.5 fill-current" /> Play all
          </Button>
        }
      />
      <List className="prism-stagger">
        {tracks.map((track, idx) => (
          <ListRow
            key={track.id}
            data-testid={`track-row-${track.title}`}
            leading={
              <ListAvatarButton
                icon={Play}
                label={`Play ${track.title}`}
                onClick={() => playQueue(tracks.map(toQueueItem), idx)}
                data-testid={`play-track-${idx}`}
              />
            }
            title={<span className="truncate">{track.title}</span>}
            detail={`${track.author_or_artist ?? "Unknown artist"}${track.subtitle ? ` — ${track.subtitle}` : ""}`}
            trailing={
              <>
                {track.duration_ms ? (
                  <span className="mr-1.5 text-xs text-muted-foreground tabular-nums">{formatDurationMs(track.duration_ms)}</span>
                ) : null}
                <AddToPlaylistButton item={track} />
                <IconButton icon={Plus} label="Add to queue" size="sm" variant="ghost" onClick={() => enqueue(toQueueItem(track))} />
              </>
            }
          />
        ))}
      </List>
    </section>
  );
}

/** Browse's overview: recent albums and artists as rails, then recent tracks as rows. */
export function MusicSection({
  home,
  onOpenAlbum,
  onOpenArtist,
}: {
  home: ListenHomeResponse;
  onOpenAlbum: (album: MediaItemSummaryDto) => void;
  onOpenArtist: (artist: ArtistSummaryDto) => void;
}) {
  if (home.recent_albums.length === 0 && home.recent_tracks.length === 0) return <EmptyState icon={Headphones} title="No music yet" />;
  return (
    <div className="space-y-8">
      <Progressive first={1} step={1}>
      {home.recent_albums.length > 0 && (
        <Rail title="Albums" itemClassName="w-36 sm:w-44">
          {home.recent_albums.map((album) => (
            <AudioCard key={album.id} item={album} onClick={() => onOpenAlbum(album)} onPlay={() => void playChildrenOf(album.id)} />
          ))}
        </Rail>
      )}
      <ArtistsShelf artists={home.artists ?? []} onOpen={onOpenArtist} />
      <TrackList tracks={home.recent_tracks} />
      </Progressive>
    </div>
  );
}
