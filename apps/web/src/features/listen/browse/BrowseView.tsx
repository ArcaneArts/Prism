import { Disc3, Mic2, Music, Tags } from "lucide-react";
import type { ArtistSummaryDto, ListenHomeResponse, MediaItemSummaryDto } from "@prism/api-client";
import { EmptyState, MediaGrid, PosterCard, Skeleton } from "@prism/ui";
import { useListenArtists, useListenGenres, useListenItems } from "../../../lib/queries";
import { playChildrenOf } from "../audio";
import { AudioCard } from "../AudioCard";
import { AudiobooksSection, ContinueListening, PodcastsSection } from "../LibrarySections";
import { MusicSection, TrackList } from "../MusicSection";
import { ArtistCard, RecentPlaylistsShelf, artifactUrl, plural } from "../MusicShelves";
import { BrowseTiles, type BrowseCategory } from "./BrowseTiles";

export interface BrowseOpeners {
  onOpenAlbum: (album: MediaItemSummaryDto) => void;
  onOpenArtist: (artist: ArtistSummaryDto) => void;
  onOpenAudiobook: (book: MediaItemSummaryDto) => void;
  onOpenGenre: (genre: string) => void;
  onOpenPlaylist: (id: string) => void;
}

const Loading = () => <Skeleton className="h-40 w-full" />;

/**
 * Listen > Browse: category tiles, then either the overview (recent playlists, albums, artists,
 * tracks) or the picked category in full.
 */
export function BrowseView({
  home,
  libraryId,
  category,
  onCategory,
  ...open
}: BrowseOpeners & {
  home: ListenHomeResponse;
  libraryId: string | null;
  category: BrowseCategory | null;
  onCategory: (next: BrowseCategory | null) => void;
}) {
  return (
    <div className="space-y-8" data-testid="browse-view" data-category={category ?? "overview"}>
      <BrowseTiles value={category} onChange={onCategory} />
      {category === null && (
        <>
          <RecentPlaylistsShelf playlists={home.recent_playlists ?? []} onOpen={open.onOpenPlaylist} />
          <MusicSection home={home} onOpenAlbum={open.onOpenAlbum} onOpenArtist={open.onOpenArtist} />
        </>
      )}
      {category === "artists" && <AllArtists libraryId={libraryId} onOpen={open.onOpenArtist} />}
      {category === "genres" && <AllGenres libraryId={libraryId} onOpen={open.onOpenGenre} />}
      {category === "albums" && <AllAlbums libraryId={libraryId} onOpen={open.onOpenAlbum} />}
      {category === "songs" && <AllSongs libraryId={libraryId} />}
      {category === "podcasts" && <AllPodcasts home={home} libraryId={libraryId} />}
      {category === "audiobooks" && <AllAudiobooks home={home} libraryId={libraryId} onOpen={open.onOpenAudiobook} />}
    </div>
  );
}

function AllArtists({ libraryId, onOpen }: { libraryId: string | null; onOpen: (a: ArtistSummaryDto) => void }) {
  const artists = useListenArtists(libraryId).data;
  if (!artists) return <Loading />;
  if (artists.length === 0) return <EmptyState icon={Mic2} title="No artists yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger">
      {artists.map((artist) => (
        <ArtistCard key={artist.name} artist={artist} onOpen={onOpen} />
      ))}
    </MediaGrid>
  );
}

function AllGenres({ libraryId, onOpen }: { libraryId: string | null; onOpen: (genre: string) => void }) {
  const genres = useListenGenres(libraryId).data;
  if (!genres) return <Loading />;
  if (genres.length === 0) return <EmptyState icon={Tags} title="No genres yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger">
      {genres.map((g) => (
        <PosterCard
          key={g.name}
          shape="square"
          playable={false}
          title={g.name}
          subtitle={plural(g.track_count, "song")}
          art={g.cover_artifact_ids.map(artifactUrl)}
          placeholderIcon={Tags}
          onClick={() => onOpen(g.name)}
          testid={`genre-card-${g.name}`}
        />
      ))}
    </MediaGrid>
  );
}

function AllAlbums({ libraryId, onOpen }: { libraryId: string | null; onOpen: (a: MediaItemSummaryDto) => void }) {
  const albums = useListenItems("album", { libraryId }).data;
  if (!albums) return <Loading />;
  if (albums.length === 0) return <EmptyState icon={Disc3} title="No albums yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger">
      {albums.map((album) => (
        <AudioCard key={album.id} item={album} onClick={() => onOpen(album)} onPlay={() => void playChildrenOf(album.id)} />
      ))}
    </MediaGrid>
  );
}

function AllSongs({ libraryId }: { libraryId: string | null }) {
  const tracks = useListenItems("track", { libraryId }).data;
  if (!tracks) return <Loading />;
  if (tracks.length === 0) return <EmptyState icon={Music} title="No songs yet" />;
  return <TrackList tracks={tracks} title="Songs" />;
}

function AllPodcasts({ home, libraryId }: { home: ListenHomeResponse; libraryId: string | null }) {
  const episodes = useListenItems("podcast_episode", { libraryId }).data;
  return (
    <>
      <ContinueListening items={home.continue_listening} kind="podcast_episode" />
      {episodes ? <PodcastsSection episodes={episodes} /> : <Loading />}
    </>
  );
}

function AllAudiobooks({ home, libraryId, onOpen }: { home: ListenHomeResponse; libraryId: string | null; onOpen: (b: MediaItemSummaryDto) => void }) {
  const books = useListenItems("audiobook", { libraryId }).data;
  return (
    <>
      <ContinueListening items={home.continue_listening} kind="audiobook" />
      {books ? <AudiobooksSection books={books} onOpen={onOpen} /> : <Loading />}
    </>
  );
}
