import { Play } from "lucide-react";
import type { ArtistSummaryDto, MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Button, Dialog, List, ListRow, Rail, Skeleton } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { useArtist } from "../../lib/queries";
import { toQueueItem } from "./audio";
import { AudioCard } from "./AudioCard";

/** One album artist: their albums (newest first) and every track on them. */
export function ArtistDialog({
  artist,
  libraryId,
  onOpenAlbum,
  onClose,
}: {
  artist: ArtistSummaryDto;
  libraryId: string | null;
  onOpenAlbum: (album: MediaItemSummaryDto) => void;
  onClose: () => void;
}) {
  const { playQueue } = useAudioStore();
  const detail = useArtist(artist.name, libraryId).data;
  const tracks = detail?.tracks ?? [];
  const play = (idx: number) => {
    playQueue(tracks.map(toQueueItem), idx);
    onClose();
  };
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={artist.name}
      data-testid="artist-dialog"
      footer={
        tracks.length > 0 ? (
          <Button size="sm" onClick={() => play(0)} data-testid="artist-play-all">
            <Play className="h-3.5 w-3.5 fill-current" /> Play all
          </Button>
        ) : undefined
      }
    >
      <p className="text-sm text-muted-foreground">
        {artist.album_count} album{artist.album_count === 1 ? "" : "s"} · {artist.track_count} track{artist.track_count === 1 ? "" : "s"}
      </p>
      {!detail ? (
        <Skeleton className="h-40 w-full" />
      ) : (
        <div className="space-y-5">
          {detail.albums.length > 0 && (
            <Rail itemClassName="w-28 sm:w-32">
              {detail.albums.map((album) => (
                <AudioCard key={album.id} item={album} onClick={() => onOpenAlbum(album)} />
              ))}
            </Rail>
          )}
          <List>
            {tracks.map((track, idx) => (
              <ListRow
                key={track.id}
                className="min-h-11"
                onClick={() => play(idx)}
                title={<span className="truncate font-normal">{track.title}</span>}
                detail={track.subtitle ?? undefined}
                data-testid={`artist-track-${track.title}`}
                trailing={
                  track.duration_ms ? <span className="text-xs text-muted-foreground tabular-nums">{formatDurationMs(track.duration_ms)}</span> : undefined
                }
              />
            ))}
          </List>
        </div>
      )}
    </Dialog>
  );
}
