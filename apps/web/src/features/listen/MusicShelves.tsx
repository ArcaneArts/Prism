import { ListMusic, Mic2 } from "lucide-react";
import type { ArtistSummaryDto, PlaylistShelfDto } from "@prism/api-client";
import { PosterCard, Rail } from "@prism/ui";
import { prismClient } from "../../lib/store";

const artifactUrl = (id: string) => prismClient.absoluteUrl(`/api/v1/artifacts/${id}`);

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** Playlists the listener played or changed most recently; a cover mosaic when a playlist has no cover. */
export function RecentPlaylistsShelf({ playlists, onOpen }: { playlists: PlaylistShelfDto[]; onOpen: (id: string) => void }) {
  if (playlists.length === 0) return null;
  return (
    <Rail title="Recent playlists" itemClassName="w-36 sm:w-44" testid="recent-playlists-shelf">
      {playlists.map(({ playlist, cover_artifact_ids }) => (
        <PosterCard
          key={playlist.id}
          shape="square"
          title={playlist.name}
          subtitle={playlist.is_owner ? plural(playlist.item_count, "track") : `by ${playlist.owner_display_name}`}
          art={cover_artifact_ids.map(artifactUrl)}
          placeholderIcon={ListMusic}
          onClick={() => onOpen(playlist.id)}
          testid={`recent-playlist-${playlist.name}`}
        />
      ))}
    </Rail>
  );
}

export function ArtistsShelf({ artists, onOpen }: { artists: ArtistSummaryDto[]; onOpen: (artist: ArtistSummaryDto) => void }) {
  if (artists.length === 0) return null;
  return (
    <Rail title="Artists" itemClassName="w-36 sm:w-44" testid="artists-shelf">
      {artists.map((artist) => {
        const art = artist.picture_artifact_id ?? artist.cover_artifact_id;
        return (
          <PosterCard
            key={artist.name}
            shape="square"
            playable={false}
            title={artist.name}
            subtitle={plural(artist.album_count, "album")}
            art={art ? artifactUrl(art) : null}
            placeholderIcon={Mic2}
            onClick={() => onOpen(artist)}
            testid={`artist-card-${artist.name}`}
          />
        );
      })}
    </Rail>
  );
}
