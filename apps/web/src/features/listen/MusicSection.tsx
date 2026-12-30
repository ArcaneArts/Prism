import type { ReactNode } from "react";
import { Headphones, Play, Plus } from "lucide-react";
import type { ArtistSummaryDto, ListenHomeResponse, MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Button, EmptyState, IconButton, List, ListAvatarButton, ListRow, Progressive, Rail, SectionHeader, cn } from "@prism/ui";
import { LONG_LIST } from "../../components/MorePages";
import { useAudioStore } from "../../lib/audioStore";
import { AddToPlaylistButton } from "./playlists";
import { playAll, playChildrenOf, toQueueItem } from "./audio";
import { AudioCard } from "./AudioCard";
import { PodcastsSection } from "./LibrarySections";
import { ArtistsShelf } from "./MusicShelves";

/** Songs as rows with Play all; a row's play button plays the list from that song. */
export function TrackList({ tracks, title, onPlay, more }: {
  tracks: MediaItemSummaryDto[];
  title?: string;
  /** Plays the list from a row, when there is more of it than `tracks`. */
  onPlay?: (index: number) => void;
  /** What loads the rest, under the rows. */
  more?: ReactNode;
}) {
  const { playQueue, enqueue } = useAudioStore();
  const play = onPlay ?? ((index: number) => playQueue(tracks.map(toQueueItem), index));
  if (tracks.length === 0) return null;
  const playAllButton = (
    <Button size="sm" variant="secondary" onClick={() => play(0)} data-testid="play-all-tracks-btn">
      <Play className="h-3.5 w-3.5 fill-current" /> Play all
    </Button>
  );
  return (
    <section className="space-y-2">
      {title ? <SectionHeader title={title} action={playAllButton} /> : playAllButton}
      <List className={cn("prism-stagger", LONG_LIST)}>
        {tracks.map((track, idx) => (
          <ListRow
            key={track.id}
            data-testid={`track-row-${track.title}`}
            leading={
              <ListAvatarButton
                icon={Play}
                label={`Play ${track.title}`}
                onClick={() => play(idx)}
                data-testid={`play-track-${idx}`}
              />
            }
            title={<span className="truncate">{track.title}</span>}
            detail={[track.author_or_artist, track.subtitle].filter(Boolean).join(" · ")}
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
        {more}
      </List>
    </section>
  );
}

/** Overview previews recent titles. The category tabs open the full lists. */
export function MusicSection({
  home,
  onOpenAlbum,
  onOpenArtist,
  onOpenAudiobook,
  children,
}: {
  children?: ReactNode;
  home: ListenHomeResponse;
  onOpenAlbum: (album: MediaItemSummaryDto) => void;
  onOpenArtist: (artist: ArtistSummaryDto) => void;
  onOpenAudiobook: (book: MediaItemSummaryDto) => void;
}) {
  const artists = home.artists ?? [];
  const books = home.recent_audiobooks.slice(0, 8);
  const episodes = home.recent_audio_podcasts.slice(0, 3);
  if (!children && ![home.recent_albums, books, episodes, artists, home.recent_tracks].some((items) => items.length)) {
    return <EmptyState icon={Headphones} title="No audio yet" />;
  }
  return (
    <div className="space-y-5">
      <Progressive first={1} step={1}>
        {home.recent_albums.length > 0 && (
          <Rail title="Recent albums" className="space-y-1" itemClassName="w-36 sm:w-44">
            {home.recent_albums.map((album) => (
              <AudioCard key={album.id} item={album} onClick={() => onOpenAlbum(album)} onPlay={() => void playChildrenOf(album.id)} />
            ))}
          </Rail>
        )}
        {books.length > 0 && (
          <Rail title="Recent audiobooks" className="space-y-1" itemClassName="w-36 sm:w-44">
            {books.map((book) => (
              <AudioCard key={book.id} item={book} onClick={() => onOpenAudiobook(book)} onPlay={() => playAll([book])} />
            ))}
          </Rail>
        )}
        {episodes.length > 0 && (
          <section className="space-y-1">
            <SectionHeader title="Recent podcast episodes" />
            <PodcastsSection episodes={episodes} onPlay={(index) => playAll(episodes, index)} more={null} />
          </section>
        )}
        {children}
        {artists.length > 0 && <ArtistsShelf artists={artists} onOpen={onOpenArtist} />}
        <TrackList tracks={home.recent_tracks} title="Recent songs" />
      </Progressive>
    </div>
  );
}
