import { useMemo, useState } from "react";
import { Film, Mic, RotateCcw, Tv } from "lucide-react";
import type { MediaItemDetailDto, MediaItemSummaryDto, MissingEpisodeDto } from "@prism/api-client";
import { EmptyState, Skeleton } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { MorePages } from "../../components/MorePages";
import { useItemChildren, useMissingEpisodes, usePodcastEpisodes, type PagedList } from "../../lib/queries";
import { toQueueItem } from "../listen/audio";
import { AddToCollection } from "../watch/collections/AddToCollection";
import { TitleMenu } from "./edit/TitleMenu";
import { CastAndCrew, ExtrasRow, PartOf, Versions } from "./TitleExtras";
import { DetailFrame, DetailHero, RatingChip } from "./DetailHero";
import {
  DetailBody,
  DetailSection,
  EpisodeRow,
  FactList,
  HeroIconButton,
  MissingEpisodeRow,
  PillTabs,
  PlayButton,
  artUrl,
  inProgress,
  nextUp,
  plural,
  runtime,
  type PlayVideo,
} from "./parts";

const pad = (n?: number | null) => String(n ?? 1).padStart(2, "0");
/** `S01E03`, as the play buttons' test ids name episodes. */
export const episodeCode = (ep: MediaItemSummaryDto) => `S${pad(ep.season_number)}E${pad(ep.episode_number)}`;
const shortCode = (ep: MediaItemSummaryDto) => `S${ep.season_number ?? 1} E${ep.episode_number ?? 1}`;

/** Genres, release, rating and the file's picture and sound, under "Details". */
function detailFacts(item: MediaItemSummaryDto, detail?: MediaItemDetailDto): [string, string | null | undefined][] {
  const video = detail?.files.find((f) => f.role === "primary") ?? detail?.files[0];
  const picture = video && [
    video.height ? (video.height >= 2000 ? "4K" : `${video.height}p`) : null,
    video.hdr_format?.toUpperCase(),
    video.video_codec?.toUpperCase(),
  ].filter(Boolean).join(" · ");
  return [
    ["Genres", detail?.genres.join(", ")],
    ["Released", detail?.release_date ?? (item.year ? String(item.year) : null)],
    ["Rated", detail?.content_rating],
    ["Original title", detail?.original_title && detail.original_title !== item.title ? detail.original_title : null],
    ["Runtime", runtime(item.duration_ms)],
    ["Picture", picture || null],
    ["Sound", video?.audio_codec?.toUpperCase()],
  ];
}

/** "Starring" and "Directed by" under the overview, when the catalog had credits. */
function heroCredits(detail?: MediaItemDetailDto) {
  const names = (roles: string[], n: number) =>
    detail?.people.filter((p) => roles.includes(p.role.toLowerCase())).slice(0, n).map((p) => p.name).join(", ");
  const starring = names(["actor", "cast"], 4);
  const director = names(["director"], 2);
  return [
    ...(starring ? [{ label: "Starring", value: starring }] : []),
    ...(director ? [{ label: "Directed by", value: director }] : []),
  ];
}

const ratingMeta = (item: MediaItemSummaryDto, detail?: MediaItemDetailDto) => [
  item.year,
  detail?.content_rating ? <RatingChip>{detail.content_rating}</RatingChip> : null,
  item.rating_community ? `★ ${item.rating_community.toFixed(1)}` : null,
];

export function MoviePage({ item, detail, onPlayVideo }: { item: MediaItemSummaryDto; detail?: MediaItemDetailDto; onPlayVideo: PlayVideo }) {
  const resume = inProgress(item);
  const left = resume ? runtime((item.duration_ms ?? 0) - (item.progress?.position_ms ?? 0)) : null;
  const backdrop = artUrl(item.backdrop_artifact_id);
  const poster = artUrl(item.poster_artifact_id);
  return (
    <DetailFrame accentFrom={backdrop ?? poster} testid="movie-page">
      <DetailHero
        kicker="Movie"
        title={item.title}
        backdrop={backdrop}
        cover={poster}
        coverShape="poster"
        placeholderIcon={Film}
        meta={[...ratingMeta(item, detail), runtime(item.duration_ms), detail?.genres.slice(0, 3).join(", ")]}
        overview={item.overview}
        credits={heroCredits(detail)}
        actions={
          <>
            <PlayButton
              label={resume ? (left ? `Resume · ${left} left` : "Resume") : "Play"}
              onClick={() => onPlayVideo({ id: item.id, title: item.title, startPositionMs: resume ? item.progress?.position_ms : 0 })}
            />
            {resume && (
              <HeroIconButton icon={RotateCcw} label="Play from the beginning" testid="detail-restart-btn" onClick={() => onPlayVideo({ id: item.id, title: item.title, startPositionMs: 0 })} />
            )}
            <AddToCollection item={item} variant="hero" />
            <TitleMenu item={item} detail={detail} />
          </>
        }
      />
      <DetailBody>
        <PartOf item={item} />
        {detail && <CastAndCrew people={detail.people} />}
        <ExtrasRow detail={detail} fallbackArt={backdrop ?? poster} onPlayVideo={onPlayVideo} titlePrefix={item.title} />
        <Versions detail={detail} />
        <DetailSection title="Details">
          <FactList facts={detailFacts(item, detail)} />
        </DetailSection>
      </DetailBody>
    </DetailFrame>
  );
}

export function ShowPage({
  item,
  detail,
  focusSeasonId,
  onPlayVideo,
}: {
  item: MediaItemSummaryDto;
  detail?: MediaItemDetailDto;
  /** Season to show first (opened from one of its episodes). */
  focusSeasonId?: string | null;
  onPlayVideo: PlayVideo;
}) {
  const children = useItemChildren(item.id).data;
  // Most shows hold seasons; a few hold their episodes directly.
  const flat = Boolean(children?.length && children.every((c) => c.item_kind === "episode"));
  const seasons = flat ? [] : (children ?? []);
  const [picked, setPicked] = useState<string | null>(focusSeasonId ?? null);
  const seasonId = flat ? null : (picked ?? seasons[0]?.id ?? null);
  const seasonEpisodes = useItemChildren(seasonId).data;
  const episodes = flat ? children : seasonEpisodes;
  const next = nextUp(episodes);
  const seasonNumber = flat ? null : (seasons.find((s) => s.id === seasonId)?.season_number ?? null);
  const allMissing = useMissingEpisodes(item.id).data;
  const missing = useMemo(
    () => (allMissing ?? []).filter((m) => flat || m.season_number === seasonNumber),
    [allMissing, flat, seasonNumber],
  );
  const [showMissing, setShowMissing] = useState(true);
  const rows = useMemo(() => episodeRows(episodes ?? [], showMissing ? missing : []), [episodes, missing, showMissing]);
  const backdrop = artUrl(item.backdrop_artifact_id);
  const poster = artUrl(item.poster_artifact_id);
  const play = (ep: MediaItemSummaryDto) =>
    onPlayVideo({ id: ep.id, title: `${item.title} - ${ep.title}`, startPositionMs: inProgress(ep) ? ep.progress?.position_ms : 0 });

  return (
    <DetailFrame accentFrom={backdrop ?? poster} testid="show-page">
      <DetailHero
        kicker="TV Series"
        title={item.title}
        backdrop={backdrop}
        cover={poster}
        coverShape="poster"
        placeholderIcon={Tv}
        meta={[
          ...ratingMeta(item, detail),
          seasons.length > 0 ? plural(seasons.length, "season") : episodes ? plural(episodes.length, "episode") : null,
          detail?.genres.slice(0, 3).join(", "),
        ]}
        overview={item.overview}
        credits={heroCredits(detail)}
        actions={
          <>
            {next && <PlayButton label={`${inProgress(next) ? "Resume" : "Play"} ${shortCode(next)}`} onClick={() => play(next)} />}
            <AddToCollection item={item} variant="hero" />
            <TitleMenu item={item} detail={detail} />
          </>
        }
      />
      <DetailBody>
        <DetailSection
          title="Episodes"
          testid="show-episodes"
          action={
            missing.length > 0 ? (
              <button
                type="button"
                onClick={() => setShowMissing((v) => !v)}
                data-testid="toggle-missing-episodes"
                className="rounded-full px-3 py-1 text-sm text-muted-foreground transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_10%,transparent)] hover:text-foreground"
              >
                {showMissing ? "Hide missing" : `Show ${plural(missing.length, "missing episode")}`}
              </button>
            ) : null
          }
        >
          {seasons.length > 0 ? (
            <PillTabs
              items={seasons.map((s) => ({ id: s.id, label: s.title, testid: `season-tab-${s.title}` }))}
              value={seasonId}
              onChange={setPicked}
            />
          ) : null}
          {!episodes ? (
            <Skeleton className="h-40 w-full" />
          ) : rows.length === 0 ? (
            <EmptyState icon={Tv} title="No episodes yet" />
          ) : (
            <div className="space-y-1 prism-stagger">
              {rows.map((row) =>
                row.kind === "episode" ? (
                  <EpisodeRow
                    key={row.episode.id}
                    episode={row.episode}
                    label={`Episode ${row.episode.episode_number ?? "?"}`}
                    fallbackArt={backdrop ?? poster}
                    onPlay={() => play(row.episode)}
                    testid={`play-episode-${episodeCode(row.episode)}`}
                  />
                ) : (
                  <MissingEpisodeRow
                    key={`missing-${row.missing.season_number}-${row.missing.episode_number}`}
                    episode={row.missing}
                    testid={`missing-episode-S${pad(row.missing.season_number)}E${pad(row.missing.episode_number)}`}
                  />
                ),
              )}
            </div>
          )}
        </DetailSection>
        <ExtrasRow detail={detail} fallbackArt={backdrop ?? poster} onPlayVideo={onPlayVideo} titlePrefix={item.title} />
        <PartOf item={item} />
        {detail && <CastAndCrew people={detail.people} />}
        <DetailSection title="Details">
          <FactList facts={detailFacts(item, detail)} />
        </DetailSection>
      </DetailBody>
    </DetailFrame>
  );
}

type EpisodeListRow = { kind: "episode"; episode: MediaItemSummaryDto } | { kind: "missing"; missing: MissingEpisodeDto };

/** The season's episodes with the missing ones in their places, by season and number. */
function episodeRows(episodes: MediaItemSummaryDto[], missing: MissingEpisodeDto[]): EpisodeListRow[] {
  const order = (season?: number | null, episode?: number | null) => (season ?? 0) * 100_000 + (episode ?? 0);
  const rows: [number, EpisodeListRow][] = [
    ...episodes.map((episode): [number, EpisodeListRow] => [order(episode.season_number, episode.episode_number), { kind: "episode", episode }]),
    ...missing.map((m): [number, EpisodeListRow] => [order(m.season_number, m.episode_number), { kind: "missing", missing: m }]),
  ];
  // Stable: episodes keep their own order; a missing one goes before the episode after it.
  return rows
    .map((r, i) => ({ r, i }))
    .sort((a, b) => a.r[0] - b.r[0] || a.i - b.i)
    .map(({ r }) => r[1]);
}

/** A podcast filed as a show item: its children are the episodes. */
export function PodcastPage({ item, detail, onPlayVideo }: { item: MediaItemSummaryDto; detail?: MediaItemDetailDto; onPlayVideo: PlayVideo }) {
  const episodes = useItemChildren(item.id).data;
  return (
    <PodcastView
      title={item.title}
      author={item.author_or_artist}
      overview={item.overview}
      cover={artUrl(item.poster_artifact_id)}
      backdrop={artUrl(item.backdrop_artifact_id)}
      genres={detail?.genres}
      video={Boolean(item.is_video_podcast)}
      episodes={episodes}
      onPlayVideo={onPlayVideo}
      menu={<TitleMenu item={item} detail={detail} />}
    />
  );
}

/** A podcast known only by the show name its episodes carry (episodes aren't filed under a show item). */
export function PodcastShowPage({ show, seed, onPlayVideo }: { show: string; seed?: MediaItemSummaryDto; onPlayVideo: PlayVideo }) {
  const list = usePodcastEpisodes(show);
  const episodes = list.data;
  const withArt = episodes?.find((e) => e.poster_artifact_id) ?? seed;
  const anEpisode = seed ?? episodes?.[0];
  return (
    <PodcastView
      title={show}
      overview={null}
      cover={artUrl(withArt?.poster_artifact_id)}
      backdrop={null}
      video={false}
      episodes={episodes}
      list={list}
      onPlayVideo={onPlayVideo}
      menu={anEpisode ? <TitleMenu item={anEpisode} podcastEpisode={anEpisode} query={show} /> : null}
    />
  );
}

/** A podcast's page: newest episodes first. Video episodes play in the video player, audio in the bar. */
function PodcastView({
  title,
  author,
  overview,
  cover,
  backdrop,
  genres,
  video: videoShow,
  episodes,
  list,
  onPlayVideo,
  menu,
}: {
  menu?: React.ReactNode;
  /** The list `episodes` are the first pages of. */
  list?: PagedList;
  title: string;
  author?: string | null;
  overview?: string | null;
  cover: string | null;
  backdrop: string | null;
  genres?: string[];
  video: boolean;
  episodes: MediaItemSummaryDto[] | undefined;
  onPlayVideo: PlayVideo;
}) {
  const { playQueue } = useAudioStore();
  const video = videoShow || Boolean(episodes?.length && episodes.every((e) => e.client_tab === "watch" || e.is_video_podcast));
  const audio = (episodes ?? []).filter((e) => !(e.client_tab === "watch" || e.is_video_podcast));
  const play = (ep: MediaItemSummaryDto) => {
    if (ep.client_tab === "watch" || ep.is_video_podcast) {
      onPlayVideo({ id: ep.id, title: ep.title, startPositionMs: inProgress(ep) ? ep.progress?.position_ms : 0 });
    } else {
      playQueue(audio.map(toQueueItem), Math.max(0, audio.indexOf(ep)));
    }
  };
  const resume = episodes?.find(inProgress);
  return (
    <DetailFrame accentFrom={cover ?? backdrop} testid="podcast-page">
      <DetailHero
        kicker={video ? "Video podcast" : "Podcast"}
        title={title}
        backdrop={backdrop}
        cover={cover}
        placeholderIcon={Mic}
        byline={author && author !== title ? author : undefined}
        meta={[episodes ? plural(episodes.length, "episode", list?.hasNextPage) : null, genres?.slice(0, 3).join(", ")]}
        overview={overview}
        actions={
          <>
            {episodes && episodes.length > 0 && (
              <PlayButton label={resume ? "Resume" : "Play latest"} onClick={() => play(resume ?? episodes[0]!)} />
            )}
            {menu}
          </>
        }
      />
      <DetailBody>
        <DetailSection title="Episodes" testid="podcast-episodes">
          {!episodes ? (
            <Skeleton className="h-40 w-full" />
          ) : episodes.length === 0 ? (
            <EmptyState icon={Mic} title="No episodes yet" />
          ) : (
            <div className="space-y-1 prism-stagger">
              {episodes.map((ep, idx) => (
                <EpisodeRow
                  key={ep.id}
                  episode={ep}
                  square={!video}
                  label={ep.episode_number ? `Episode ${ep.episode_number}` : "Episode"}
                  fallbackArt={cover ?? backdrop}
                  onPlay={() => play(ep)}
                  testid={`podcast-episode-${idx}`}
                />
              ))}
              {list && <MorePages list={list} />}
            </div>
          )}
        </DetailSection>
      </DetailBody>
    </DetailFrame>
  );
}
