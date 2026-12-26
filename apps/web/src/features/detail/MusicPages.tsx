import { useState, type ReactNode } from "react";
import { BookHeadphones, Disc3, Mic2, Shuffle, Tags } from "lucide-react";
import type { ArtistSummaryDto, MediaItemDetailDto, MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Button, EmptyState, List, ListRow, MediaGrid, Rail, Skeleton } from "@prism/ui";
import { openArtist, openTitle } from "../../lib/detailStore";
import { useAudioStore } from "../../lib/audioStore";
import { useArtist, useItemChildren, useListenItems } from "../../lib/queries";
import { MorePages } from "../../components/MorePages";
import { playAll, playChildrenOf, playListed, toQueueItem } from "../listen/audio";
import { AudioCard } from "../listen/AudioCard";
import { DetailFrame, DetailHero } from "./DetailHero";
import {
  DetailBody,
  DetailSection,
  HeroIconButton,
  PlayButton,
  TrackRows,
  artUrl,
  inProgress,
  plural,
  runtime,
  totalLength,
} from "./parts";
import { TitleMenu } from "./edit/TitleMenu";
import { seriesLabel } from "./seriesLabel";

/** A track's artist when it differs from the album's (compilations, features); else nothing. */
function trackArtist(track: MediaItemSummaryDto, album: MediaItemSummaryDto): string | undefined {
  const artist = track.author_or_artist?.trim();
  if (!artist || artist.toLowerCase() === album.author_or_artist?.trim().toLowerCase()) return undefined;
  return artist;
}

/** Albums as cards: a tap opens the album, the play bubble plays it. `more` loads the rest of a rail. */
function AlbumCards({ albums, rail, more }: { albums: MediaItemSummaryDto[]; rail?: string; more?: ReactNode }) {
  const cards = albums.map((album) => (
    <AudioCard key={album.id} item={album} onClick={() => openTitle(album)} onPlay={() => void playChildrenOf(album.id)} />
  ));
  return rail ? (
    <Rail title={rail} itemClassName="w-36 sm:w-44">{cards}{more}</Rail>
  ) : (
    <MediaGrid shape="square" className="prism-stagger">{cards}</MediaGrid>
  );
}

function PlayShuffle({ items, label = "Play", play = (shuffle) => playAll(items ?? [], 0, shuffle) }: {
  items: MediaItemSummaryDto[] | undefined;
  label?: string;
  play?: (shuffle: boolean) => void;
}) {
  if (!items || items.length === 0) return null;
  return (
    <>
      <PlayButton label={label} onClick={() => play(false)} />
      <HeroIconButton icon={Shuffle} label="Shuffle" testid="detail-shuffle-btn" onClick={() => play(true)} />
    </>
  );
}

export function AlbumPage({ item, detail }: { item: MediaItemSummaryDto; detail?: MediaItemDetailDto }) {
  const tracks = useItemChildren(item.id).data;
  const artist = item.author_or_artist?.trim();
  const more = useArtist(artist ?? "", null);
  const others = (artist ? more.data?.albums ?? [] : []).filter((a) => a.id !== item.id);
  const cover = artUrl(item.poster_artifact_id);
  return (
    <DetailFrame accentFrom={cover} testid="album-page">
      <DetailHero
        kicker="Album"
        title={item.title}
        cover={cover}
        placeholderIcon={Disc3}
        byline={
          artist ? (
            <button type="button" onClick={() => openArtist(artist, null)} className="hover:underline" data-testid="detail-artist-link">
              {artist}
            </button>
          ) : undefined
        }
        meta={[item.year, tracks ? plural(tracks.length, "song") : null, totalLength(tracks), detail?.genres.slice(0, 3).join(", ")]}
        actions={
          <>
            <PlayShuffle items={tracks} />
            <TitleMenu item={item} detail={detail} />
          </>
        }
      />
      <DetailBody>
        {!tracks ? (
          <Skeleton className="h-40 w-full" />
        ) : tracks.length === 0 ? (
          <EmptyState icon={Disc3} title="No songs yet" />
        ) : (
          <TrackRows tracks={tracks} onPlay={(i) => playAll(tracks, i)} artistOf={(t) => trackArtist(t, item)} testidPrefix="album-track" />
        )}
        {others.length > 0 && <AlbumCards albums={others} rail={`More by ${artist}`} />}
      </DetailBody>
    </DetailFrame>
  );
}

const TOP_SONGS = 10;

export function ArtistPage({ name, libraryId, seed }: { name: string; libraryId: string | null; seed?: ArtistSummaryDto }) {
  const detail = useArtist(name, libraryId).data;
  const [allSongs, setAllSongs] = useState(false);
  const artist = detail?.artist ?? seed;
  const photo = artUrl(artist?.picture_artifact_id ?? artist?.cover_artifact_id);
  const tracks = detail?.tracks;
  const shown = allSongs ? tracks : tracks?.slice(0, TOP_SONGS);
  return (
    <DetailFrame accentFrom={photo} testid="artist-page">
      <DetailHero
        kicker="Artist"
        title={name}
        cover={photo}
        coverShape="circle"
        placeholderIcon={Mic2}
        meta={[artist ? plural(artist.album_count, "album") : null, artist ? plural(artist.track_count, "song") : null, totalLength(tracks)]}
        actions={<PlayShuffle items={tracks} />}
      />
      <DetailBody>
        {!detail ? (
          <Skeleton className="h-40 w-full" />
        ) : (
          <>
            {shown && shown.length > 0 && (
              <DetailSection
                title="Songs"
                action={
                  tracks && tracks.length > TOP_SONGS ? (
                    <Button size="sm" variant="ghost" onClick={() => setAllSongs((v) => !v)} data-testid="artist-all-songs">
                      {allSongs ? "Show fewer" : `Show all ${tracks.length}`}
                    </Button>
                  ) : undefined
                }
              >
                <TrackRows tracks={shown} onPlay={(i) => playAll(tracks!, i)} artistOf={(t) => t.subtitle} testidPrefix="artist-track" />
              </DetailSection>
            )}
            {detail.albums.length > 0 && (
              <DetailSection title="Albums">
                <AlbumCards albums={detail.albums} />
              </DetailSection>
            )}
          </>
        )}
      </DetailBody>
    </DetailFrame>
  );
}

export function GenrePage({ name, libraryId }: { name: string; libraryId: string | null }) {
  const albumList = useListenItems("album", { libraryId, genre: name });
  const trackList = useListenItems("track", { libraryId, genre: name });
  const albums = albumList.data;
  const tracks = trackList.data;
  const play = (index: number, shuffle = false) =>
    playListed({ kind: "track", libraryId, genre: name, items: tracks ?? [], hasMore: trackList.hasNextPage }, index, shuffle);
  const covers = (albums ?? []).flatMap((a) => artUrl(a.poster_artifact_id) ?? []).slice(0, 4);
  return (
    <DetailFrame accentFrom={covers[0] ?? null} testid="genre-page">
      <DetailHero
        kicker="Genre"
        title={name}
        covers={covers}
        placeholderIcon={Tags}
        meta={[
          albums ? plural(albums.length, "album", albumList.hasNextPage) : null,
          tracks ? plural(tracks.length, "song", trackList.hasNextPage) : null,
          trackList.hasNextPage ? null : totalLength(tracks),
        ]}
        actions={<PlayShuffle items={tracks} label="Play all" play={(shuffle) => play(0, shuffle)} />}
      />
      <DetailBody>
        {albums && albums.length > 0 && (
          <AlbumCards albums={albums} rail="Albums" more={albumList.hasNextPage && <MorePages list={albumList} />} />
        )}
        {!tracks ? (
          <Skeleton className="h-40 w-full" />
        ) : tracks.length === 0 ? (
          <EmptyState icon={Tags} title="No songs yet" />
        ) : (
          <DetailSection title="Songs">
            <TrackRows tracks={tracks} numbered={false} onPlay={play} artistOf={(t) => t.author_or_artist} testidPrefix="genre-track" more={<MorePages list={trackList} />} />
          </DetailSection>
        )}
      </DetailBody>
    </DetailFrame>
  );
}

/** An audiobook: who wrote and reads it, its overview and chapters; a chapter starts playback there. */
export function AudiobookPage({ item, detail }: { item: MediaItemSummaryDto; detail?: MediaItemDetailDto }) {
  const { playQueue } = useAudioStore();
  const chapters = detail?.chapters ?? [];
  const cover = artUrl(item.poster_artifact_id);
  const resume = inProgress(item);
  const play = (startPositionMs?: number) =>
    playQueue([{ ...toQueueItem(item), ...(startPositionMs !== undefined && { startPositionMs }) }], 0);
  return (
    <DetailFrame accentFrom={cover} testid="audiobook-page">
      <DetailHero
        kicker="Audiobook"
        title={item.title}
        cover={cover}
        placeholderIcon={BookHeadphones}
        byline={item.author_or_artist}
        meta={[
          item.subtitle ? `Narrated by ${item.subtitle}` : null,
          seriesLabel(detail?.audiobook_meta?.series_name, detail?.audiobook_meta?.series_index),
          item.year,
          runtime(item.duration_ms),
          detail?.genres.slice(0, 3).join(", "),
        ]}
        overview={detail?.summary.overview ?? item.overview}
        actions={
          <>
            <PlayButton label={resume ? "Resume" : "Listen"} testid="play-audiobook-btn" onClick={() => play()} />
            <TitleMenu item={item} detail={detail} />
          </>
        }
      />
      <DetailBody>
        {chapters.length > 0 && (
          <DetailSection title={`Chapters (${chapters.length})`}>
            <List className="prism-stagger">
              {chapters.map((ch) => (
                <ListRow
                  key={ch.id}
                  className="min-h-12"
                  onClick={() => play(ch.start_ms)}
                  title={
                    <span className="truncate font-normal">
                      <span className="mr-3 inline-block w-5 text-right tabular-nums text-muted-foreground">{ch.chapter_index + 1}</span>
                      {ch.title}
                    </span>
                  }
                  trailing={<span className="text-xs tabular-nums text-muted-foreground">{formatDurationMs(ch.start_ms)}</span>}
                />
              ))}
            </List>
          </DetailSection>
        )}
      </DetailBody>
    </DetailFrame>
  );
}
