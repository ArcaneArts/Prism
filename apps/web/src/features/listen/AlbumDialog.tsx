import { Play } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Button, Dialog, List, ListRow } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { useItemChildren } from "../../lib/queries";
import { toQueueItem } from "./audio";

/** A track's artist when it differs from the album's (compilations, features); else nothing. */
function trackArtist(track: MediaItemSummaryDto, album: MediaItemSummaryDto): string | undefined {
  const artist = track.author_or_artist?.trim();
  if (!artist || artist.toLowerCase() === album.author_or_artist?.trim().toLowerCase()) return undefined;
  return artist;
}

/** An album's tracklist; picking a track plays the album from there. */
export function AlbumDialog({ album, onClose }: { album: MediaItemSummaryDto; onClose: () => void }) {
  const { playQueue } = useAudioStore();
  const tracks = useItemChildren(album.id).data;
  const play = (idx: number) => {
    if (!tracks) return;
    playQueue(tracks.map(toQueueItem), idx);
    onClose();
  };
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={album.title}
      data-testid="album-dialog"
      footer={
        tracks && tracks.length > 0 ? (
          <Button size="sm" onClick={() => play(0)}>
            <Play className="h-3.5 w-3.5 fill-current" /> Play album
          </Button>
        ) : undefined
      }
    >
      <p className="text-sm text-muted-foreground">
        {album.author_or_artist ?? "Album"}
        {album.year ? ` · ${album.year}` : ""}
      </p>
      <List>
        {tracks?.map((track, idx) => (
          <ListRow
            key={track.id}
            className="min-h-11"
            onClick={() => play(idx)}
            title={
              <span className="truncate font-normal">
                <span className="mr-2 tabular-nums text-muted-foreground">{idx + 1}</span>
                {track.title}
              </span>
            }
            detail={trackArtist(track, album)}
            data-testid={`album-track-${track.title}`}
            trailing={
              track.duration_ms ? <span className="text-xs text-muted-foreground tabular-nums">{formatDurationMs(track.duration_ms)}</span> : undefined
            }
          />
        ))}
      </List>
    </Dialog>
  );
}
