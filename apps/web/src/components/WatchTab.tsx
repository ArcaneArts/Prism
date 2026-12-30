import { useCallback, useState, type ReactNode } from "react";
import { Film, Info, Mic, Play, Tv, Users } from "lucide-react";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import {
  ActionButton, ArtworkImage, Button, Dialog, EmptyState, Field, Input, ListAvatarButton, ListRow,
  PageActions, PosterCard, type PosterCardProps, ProgressBar, Progressive, SectionHeader, cn,
} from "@prism/ui";
import { CatalogError } from "../features/watch/CatalogError";
import { AllTitles } from "../features/watch/AllTitles";
import { MoviesView } from "../features/watch/movies/MoviesView";
import { Row } from "../features/watch/shelves";
import { artUrl, runtime } from "../features/detail/parts";
import { episodeCard } from "../features/detail/VideoPages";
import { openTitle } from "../lib/detailStore";
import { useWatchHome } from "../lib/queries";
import { resumeAtMs, resumeShare } from "../lib/resume";
import { prismClient } from "../lib/store";
import { AddToCollection, CollectionCard, CollectionsView } from "../features/watch/collections";
import { LibraryFilter, useLibraryFilter, watchLibraryScope } from "./LibraryFilter";

interface WatchTabProps {
  section: string;
  onPlayItem: (item: {
    id: string;
    title: string;
    startPositionMs?: number;
    party?: WatchPartyRoomDto | null;
  }) => void;
}

export function WatchTab({ section, onPlayItem }: WatchTabProps) {
  const library = useLibraryFilter(watchLibraryScope(section));
  const [inviteCode, setInviteCode] = useState("");
  const [joinError, setJoinError] = useState<string | null>(null);
  const [joining, setJoining] = useState(false);
  const [joinOpen, setJoinOpen] = useState(false);

  async function joinParty() {
    const code = inviteCode.trim();
    if (!code) return;
    setJoining(true);
    setJoinError(null);
    try {
      const room = await prismClient.joinWatchParty(code);
      setInviteCode("");
      setJoinOpen(false);
      onPlayItem({ id: room.item_id, title: room.item_title, party: room });
    } catch (err) {
      setJoinError(err instanceof Error ? err.message : "Could not join the watch party");
    } finally {
      setJoining(false);
    }
  }

  const play = useCallback((item: MediaItemSummaryDto) =>
    onPlayItem({ id: item.id, title: item.title, startPositionMs: resumeAtMs(item) }), [onPlayItem]);
  /** A tap opens the title's page; the play bubble plays (resumes) it. Shows only open. */
  const card = useCallback((item: MediaItemSummaryDto, gridArt?: PosterCardProps["gridArt"]) => (
    <PosterCard
      key={item.id}
      {...cardText(item)}
      meta={item.rating_community ? `★ ${item.rating_community.toFixed(1)}` : undefined}
      art={artUrl(item.poster_artifact_id)}
      gridArt={gridArt}
      placeholderIcon={item.item_kind === "series" ? Tv : item.item_kind === "podcast_episode" ? Mic : Film}
      progress={resumeShare(item)}
      onClick={() => openTitle(item)}
      playable={item.item_kind !== "series"}
      onPlay={item.item_kind === "series" ? undefined : () => play(item)}
      testid={`media-card-${item.title}`}
      corner={
        item.item_kind === "movie" || item.item_kind === "series" ? (
          // Pointer screens reveal it on hover; touch screens add from the title's page.
          <span className="block opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100 [@media(hover:none)]:hidden">
            <AddToCollection item={item} variant="card" />
          </span>
        ) : undefined
      }
    />
  ), [play]);
  const shelfCard = useCallback((item: MediaItemSummaryDto) => card(item), [card]);

  return (
    <div className="space-y-8" data-testid="watch-tab">
      <PageActions>
        <ActionButton icon={Users} label="Join party" variant="outline" onClick={() => setJoinOpen(true)} data-testid="join-watch-party-open" />
      </PageActions>
      <Dialog
        open={joinOpen}
        onClose={() => setJoinOpen(false)}
        title="Join a watch party"
        onSubmit={() => void joinParty()}
        error={joinError}
        footer={
          <Button type="submit" size="sm" disabled={joining || !inviteCode.trim()} data-testid="join-watch-party-btn">
            {joining ? "Joining…" : "Join"}
          </Button>
        }
      >
        <Field label="Invite code">
          <Input
            className="font-mono uppercase tracking-widest"
            value={inviteCode}
            maxLength={12}
            autoComplete="off"
            onChange={(e) => setInviteCode(e.target.value)}
            data-testid="join-watch-party-input"
          />
        </Field>
      </Dialog>
      <LibraryFilter {...library} />

      {section === "movies" ? (
        <MoviesView libraryId={library.value} card={card} />
      ) : (
        <WatchShelves section={section} libraryId={library.value} card={shelfCard} play={play} />
      )}
    </div>
  );
}

function cardText(item: MediaItemSummaryDto) {
  if (item.item_kind === "episode") return episodeCard(item);
  const subtitle = item.item_kind === "podcast_episode" ? item.author_or_artist?.trim() || "Podcast" : item.year;
  return { title: item.title, subtitle };
}

type PlayItem = (item: MediaItemSummaryDto) => void;

/** Shows and podcasts borrow the Home shelves while their grids load. Collections uses them as choices. */
function WatchShelves({ section, libraryId, card, play }: {
  section: string;
  libraryId?: string;
  card: (item: MediaItemSummaryDto) => ReactNode;
  play: PlayItem;
}) {
  const query = useWatchHome(libraryId ?? null);
  const home = query.data;
  const movies = home?.recent_movies ?? [];
  const series = home?.recent_series ?? [];
  const podcasts = home?.recent_video_podcasts ?? [];

  if (section === "collections") return <CollectionsView choices={[...movies, ...series]} />;
  if (section === "shows") {
    return (
      <AllTitles
        kind="series"
        libraryId={libraryId}
        newest={series}
        card={card}
        empty={<EmptyState icon={Tv} title="No shows" />}
        testid="shows-grid"
      />
    );
  }
  if (section === "podcasts") {
    return (
      <AllTitles
        kind="podcast_episode"
        libraryId={libraryId}
        newest={podcasts}
        card={card}
        empty={<EmptyState icon={Mic} title="No video podcasts" />}
        testid="watch-video-podcasts-section"
      />
    );
  }
  if (!home) {
    return query.isError ? (
      <CatalogError title="Couldn’t load Watch" error={query.error} retry={() => void query.refetch()} />
    ) : null;
  }
  const { featured, continue_watching: resume, up_next: next, collections = [] } = home;
  if (!featured && [resume, next, movies, collections, series, podcasts].every((items) => !items.length)) {
    return <EmptyState icon={Film} title="Nothing to watch yet" />;
  }

  const single = resume.length === 1 ? resume[0] : undefined;
  return (
    <div className="prism-stagger space-y-6 md:space-y-8 max-md:[&_.snap-x]:scroll-px-3">
      <Progressive first={3} step={1}>
        {featured && <Featured key={`featured-${featured.id}`} item={featured} play={play} />}
        {single ? (
          <ResumeRow key={`resume-${single.id}`} item={single} play={play} />
        ) : resume.length > 0 && (
          <Row title="Continue watching" testid="watch-continue">{resume.map(card)}</Row>
        )}
        {next.length > 0 && <Row title="Up next" testid="watch-up-next">{next.map(card)}</Row>}
        {movies.length > 0 && <Row title="Movies">{movies.map(card)}</Row>}
        {collections.length > 0 && (
          <Row title="Collections" testid="collections-row">
            {collections.map((c) => <CollectionCard key={c.id} collection={c} />)}
          </Row>
        )}
        {series.length > 0 && <Row title="Shows">{series.map(card)}</Row>}
        {podcasts.length > 0 && (
          <Row title="Podcasts" testid="watch-video-podcasts-section">{podcasts.map(card)}</Row>
        )}
      </Progressive>
    </div>
  );
}

function Featured({ item, play }: { item: MediaItemSummaryDto; play: PlayItem }) {
  const [failed, setFailed] = useState<string[]>([]);
  const art = [item.backdrop_artifact_id, item.poster_artifact_id].map(artUrl).find((url) => url && !failed.includes(url));
  const series = item.item_kind === "series";
  const meta = [item.year, runtime(item.duration_ms), item.rating_community && `★ ${item.rating_community.toFixed(1)}`]
    .filter(Boolean).join(" · ");

  return (
    <section className={cn(art && "relative flex min-h-60 items-end overflow-hidden rounded-2xl bg-muted md:min-h-72")}>
      {art && (
        <>
          <ArtworkImage
            src={art}
            alt=""
            onError={() => setFailed((urls) => [...urls, art])}
            className="absolute inset-0 h-full w-full object-cover opacity-35"
          />
          <div className="absolute inset-0 bg-gradient-to-t from-background via-background/65 to-transparent" />
        </>
      )}
      <div className={cn("min-w-0 max-w-2xl space-y-3", art && "relative p-5 md:p-8")}>
        <div className="space-y-1">
          <h2 className="break-words text-3xl font-bold tracking-tight md:text-4xl">{item.title}</h2>
          {meta && <p className="text-sm text-muted-foreground">{meta}</p>}
        </div>
        {item.overview && <p className="line-clamp-2 text-sm text-foreground/80 md:line-clamp-3">{item.overview}</p>}
        <div className="flex flex-wrap gap-2">
          <Button size="lg" onClick={() => series ? openTitle(item) : play(item)} data-testid="hero-play-btn">
            <Play className="h-4 w-4 fill-current" />
            {series ? "Episodes" : resumeAtMs(item) > 0 ? "Resume" : "Play"}
          </Button>
          {!series && (
            <Button size="lg" variant="secondary" onClick={() => openTitle(item)} data-testid="hero-info-btn">
              <Info className="h-4 w-4" /> Details
            </Button>
          )}
        </div>
      </div>
    </section>
  );
}

function ResumeRow({ item, play }: { item: MediaItemSummaryDto; play: PlayItem }) {
  const { title, subtitle } = cardText(item);
  const remaining = item.duration_ms && runtime(item.duration_ms - resumeAtMs(item));
  const share = resumeShare(item);
  const status = remaining ? `${remaining} left` : `${Math.round(share * 100)}% watched`;
  const name = item.item_kind === "episode" ? `${title} · ${subtitle}` : title;
  return (
    <section className="max-w-2xl space-y-1" data-testid="watch-continue">
      <SectionHeader title="Continue watching" />
      <ListRow
        className="-mx-3"
        leading={
          <ListAvatarButton
            icon={Play}
            label={`Resume ${name}`}
            className="size-11"
            onClick={() => play(item)}
            data-testid={`media-card-${item.title}-play`}
          />
        }
        title={
          <button
            type="button"
            className="min-h-11 w-full rounded text-left hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            aria-label={`Details for ${name}`}
            data-testid={`media-card-${item.title}`}
            onClick={() => openTitle(item)}
          >
            <span className="line-clamp-2 break-words">{title}</span>
            <span className="flex gap-1 text-xs font-normal text-muted-foreground">
              {subtitle && <span className="truncate">{subtitle}</span>}
              <span className="shrink-0">{subtitle ? "· " : ""}{status}</span>
            </span>
          </button>
        }
        detail={<ProgressBar value={share} aria-label={name} data-progress={share} className="mt-1.5" />}
        trailing={item.item_kind === "movie" && <AddToCollection item={item} variant="card" />}
      />
    </section>
  );
}
