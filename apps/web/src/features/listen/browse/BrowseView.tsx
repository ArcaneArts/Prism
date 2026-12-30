import { Disc3, Mic2, Music, Tags } from "lucide-react";
import type { ArtistSummaryDto, ListenHomeResponse, MediaItemSummaryDto } from "@prism/api-client";
import { EmptyState, MediaGrid, PosterCard, Skeleton } from "@prism/ui";
import { MorePages } from "../../../components/MorePages";
import { useListenArtists, useListenGenres, useListenItems } from "../../../lib/queries";
import { playChildrenOf, playListed } from "../audio";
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
    <div className="space-y-4" data-testid="browse-view" data-category={category ?? "overview"}>
      <BrowseTiles value={category} onChange={onCategory} />
      <div role="tabpanel" id="browse-panel" aria-labelledby={`browse-tab-${category ?? "overview"}`} className="space-y-5">
        {category === null && (
          <MusicSection
            home={home}
            onOpenAlbum={open.onOpenAlbum}
            onOpenArtist={open.onOpenArtist}
            onOpenAudiobook={open.onOpenAudiobook}
          >
            {!!home.recent_playlists?.length && <RecentPlaylistsShelf playlists={home.recent_playlists} onOpen={open.onOpenPlaylist} />}
          </MusicSection>
        )}
        {category === "artists" && <AllArtists libraryId={libraryId} onOpen={open.onOpenArtist} />}
        {category === "genres" && <AllGenres libraryId={libraryId} onOpen={open.onOpenGenre} />}
        {category === "albums" && <AllAlbums libraryId={libraryId} onOpen={open.onOpenAlbum} />}
        {category === "songs" && <AllSongs libraryId={libraryId} />}
        {category === "podcasts" && <AllPodcasts home={home} libraryId={libraryId} />}
        {category === "audiobooks" && <AllAudiobooks home={home} libraryId={libraryId} onOpen={open.onOpenAudiobook} />}
      </div>
    </div>
  );
}

function AllArtists({ libraryId, onOpen }: { libraryId: string | null; onOpen: (a: ArtistSummaryDto) => void }) {
  const list = useListenArtists(libraryId);
  const artists = list.data;
  if (!artists) return <Loading />;
  if (artists.length === 0) return <EmptyState icon={Mic2} title="No artists yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger" data-testid="all-artists">
      {artists.map((artist) => (
        <ArtistCard key={artist.name} artist={artist} onOpen={onOpen} />
      ))}
      <MorePages list={list} />
    </MediaGrid>
  );
}

function AllGenres({ libraryId, onOpen }: { libraryId: string | null; onOpen: (genre: string) => void }) {
  const list = useListenGenres(libraryId);
  const genres = list.data;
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
      <MorePages list={list} />
    </MediaGrid>
  );
}

function AllAlbums({ libraryId, onOpen }: { libraryId: string | null; onOpen: (a: MediaItemSummaryDto) => void }) {
  const list = useListenItems("album", { libraryId });
  const albums = list.data;
  if (!albums) return <Loading />;
  if (albums.length === 0) return <EmptyState icon={Disc3} title="No albums yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger" data-testid="all-albums">
      {albums.map((album) => (
        <AudioCard key={album.id} item={album} onClick={() => onOpen(album)} onPlay={() => void playChildrenOf(album.id)} />
      ))}
      <MorePages list={list} />
    </MediaGrid>
  );
}

function AllSongs({ libraryId }: { libraryId: string | null }) {
  const list = useListenItems("track", { libraryId });
  const tracks = list.data;
  if (!tracks) return <Loading />;
  if (tracks.length === 0) return <EmptyState icon={Music} title="No songs yet" />;
  return (
    <TrackList
      tracks={tracks}
      onPlay={(index) => playListed({ kind: "track", libraryId, items: tracks, hasMore: list.hasNextPage }, index)}
      more={<MorePages list={list} />}
    />
  );
}

function AllPodcasts({ home, libraryId }: { home: ListenHomeResponse; libraryId: string | null }) {
  const list = useListenItems("podcast_episode", { libraryId });
  const episodes = list.data;
  return (
    <>
      <ContinueListening items={home.continue_listening} kind="podcast_episode" />
      {episodes ? (
        <PodcastsSection
          episodes={episodes}
          onPlay={(index) => playListed({ kind: "podcast_episode", libraryId, items: episodes, hasMore: list.hasNextPage }, index)}
          more={<MorePages list={list} />}
        />
      ) : (
        <Loading />
      )}
    </>
  );
}

function AllAudiobooks({ home, libraryId, onOpen }: { home: ListenHomeResponse; libraryId: string | null; onOpen: (b: MediaItemSummaryDto) => void }) {
  const list = useListenItems("audiobook", { libraryId });
  return (
    <>
      <ContinueListening items={home.continue_listening} kind="audiobook" />
      {list.data ? <AudiobooksSection books={list.data} onOpen={onOpen} more={<MorePages list={list} />} /> : <Loading />}
    </>
  );
}
