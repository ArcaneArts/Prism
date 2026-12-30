import { useState } from "react";
import { Film, Info, Mic, Play, Tv, Users } from "lucide-react";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import { ArtworkImage, ActionButton, Badge, Button, Dialog, EmptyState, Field, Input, PageActions, PosterCard, Progressive } from "@prism/ui";
import { CatalogError } from "../features/watch/CatalogError";
import { AllTitles } from "../features/watch/AllTitles";
import { MoviesView } from "../features/watch/movies/MoviesView";
import { Row } from "../features/watch/shelves";
import { episodeCard } from "../features/detail/VideoPages";
import { openTitle } from "../lib/detailStore";
import { useWatchHome } from "../lib/queries";
import { resumeAtMs, resumeShare } from "../lib/resume";
import { prismClient } from "../lib/store";
import { AddToCollection, CollectionCard, CollectionsView } from "../features/watch/collections";
import { LibraryFilter } from "./LibraryFilter";

interface WatchTabProps {
  section: string;
  onPlayItem: (item: {
    id: string;
    title: string;
    startPositionMs?: number;
    party?: WatchPartyRoomDto | null;
  }) => void;
  /** Absent on sub-profiles, which have no Import mode. */
  onGoPending?: () => void;
}

export function WatchTab({ section, onPlayItem, onGoPending }: WatchTabProps) {
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | undefined>(undefined);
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

  const homeQuery = useWatchHome(selectedLibraryId ?? null);

  const home = homeQuery.data;

  function posterUrl(item: MediaItemSummaryDto): string | null {
    return item.poster_artifact_id
      ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.poster_artifact_id}`)
      : null;
  }

  function backdropUrl(item: MediaItemSummaryDto): string | null {
    const id = item.backdrop_artifact_id ?? item.poster_artifact_id;
    return id ? prismClient.absoluteUrl(`/api/v1/artifacts/${id}`) : null;
  }

  /** A card's title and what's under it: a podcast episode's show, else the year (never the raw kind). */
  const cardText = (item: MediaItemSummaryDto) =>
    item.item_kind === "episode"
      ? episodeCard(item)
      : { title: item.title, subtitle: item.item_kind === "podcast_episode" ? item.author_or_artist?.trim() || "Podcast" : (item.year ?? undefined) };
  const play = (item: MediaItemSummaryDto) =>
    onPlayItem({ id: item.id, title: item.title, startPositionMs: resumeAtMs(item) });
  const openSeries = openTitle;
  /** A tap opens the title's page; the play bubble plays (resumes) it. Shows only open. */
  const card = (item: MediaItemSummaryDto, where?: "rail") => (
    <PosterCard
      key={item.id}
      {...cardText(item)}
      meta={item.rating_community ? `★ ${item.rating_community.toFixed(1)}` : undefined}
      art={posterUrl(item)}
      placeholderIcon={item.item_kind === "series" ? Tv : item.item_kind === "podcast_episode" ? Mic : Film}
      progress={resumeShare(item)}
      onClick={() => openTitle(item)}
      playable={item.item_kind !== "series"}
      onPlay={item.item_kind === "series" ? undefined : () => play(item)}
      testid={`${where === "rail" ? "rail-card" : "media-card"}-${item.title}`}
      corner={
        item.item_kind === "movie" || item.item_kind === "series" ? (
          // Pointer screens reveal it on hover; touch screens add from the title's page.
          <span className="block opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100 [@media(hover:none)]:hidden">
            <AddToCollection item={item} variant="card" />
          </span>
        ) : undefined
      }
    />
  );

  const movies = home?.recent_movies ?? [];
  const series = home?.recent_series ?? [];
  const videoPodcasts = home?.recent_video_podcasts ?? [];
  const collectionCards = (home?.collections ?? []).map((c) => <CollectionCard key={c.id} collection={c} />);
  const collectionsRail = collectionCards.length > 0 && (
    <Row title="Collections" testid="collections-row">
      {collectionCards}
    </Row>
  );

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
      <div className="flex flex-wrap items-center gap-2 empty:hidden">
        <LibraryFilter value={selectedLibraryId} onChange={setSelectedLibraryId} />
        {onGoPending && home && home.pending_count > 0 && (
          <Button size="sm" variant="secondary" onClick={onGoPending}>
            {home.pending_count} pending
          </Button>
        )}
      </div>

      {/* Shelves mount a frame apart (the first three at once), so a big library never stalls the switch. */}
      {section === "home" && (
        <Progressive first={3} step={1}>
          {!home && homeQuery.isError ? (
            <CatalogError title="Couldn’t load Watch" error={homeQuery.error} retry={() => void homeQuery.refetch()} />
          ) : home?.featured ? (
            <div className="relative overflow-hidden rounded-2xl border border-border bg-muted min-h-[240px] md:min-h-[280px] flex items-end">
              {backdropUrl(home.featured) && (
                <ArtworkImage
                  src={backdropUrl(home.featured)!}
                  alt={home.featured.title}
                  className="absolute inset-0 h-full w-full object-cover opacity-35"
                />
              )}
              <div className="absolute inset-0 bg-gradient-to-t from-background via-background/65 to-transparent" />
              <div className="relative z-10 p-5 md:p-8 max-w-2xl space-y-3">
                <div className="flex items-center gap-2">
                  {home.featured.year && <Badge variant="secondary">{home.featured.year}</Badge>}
                  {home.featured.rating_community && (
                    <Badge variant="outline">★ {home.featured.rating_community.toFixed(1)}</Badge>
                  )}
                </div>
                <h2 className="text-2xl md:text-4xl font-bold tracking-tight">{home.featured.title}</h2>
                {home.featured.overview && (
                  <p className="text-sm text-foreground/80 line-clamp-2 md:line-clamp-3">{home.featured.overview}</p>
                )}
                <div className="flex flex-wrap gap-2 pt-1">
                  <Button
                    size="lg"
                    onClick={() =>
                      home.featured!.item_kind === "series" ? openSeries(home.featured!) : play(home.featured!)
                    }
                    data-testid="hero-play-btn"
                  >
                    <Play className="h-4 w-4 fill-current" />
                    {home.featured.item_kind === "series" ? "Episodes" : "Play"}
                  </Button>
                  {home.featured.item_kind !== "series" && (
                    <Button size="lg" variant="secondary" onClick={() => openTitle(home.featured!)} data-testid="hero-info-btn">
                      <Info className="h-4 w-4" /> Details
                    </Button>
                  )}
                </div>
              </div>
            </div>
          ) : (
            home && <EmptyState icon={Film} title="Nothing to watch yet" />
          )}

          {home && home.continue_watching.length > 0 && (
            <Row title="Continue watching" testid="watch-continue">{home.continue_watching.map((i) => card(i))}</Row>
          )}
          {home && home.up_next.length > 0 && (
            <Row title="Up next" testid="watch-up-next">{home.up_next.map((i) => card(i))}</Row>
          )}
          {movies.length > 0 && <Row title="Movies">{movies.map((i) => card(i))}</Row>}
          {collectionsRail}
          {series.length > 0 && <Row title="Shows">{series.map((i) => card(i))}</Row>}
          {videoPodcasts.length > 0 && (
            <Row title="Podcasts" testid="watch-video-podcasts-section">
              {videoPodcasts.map((i) => card(i))}
            </Row>
          )}
        </Progressive>
      )}

      {section === "movies" && (
        <MoviesView
          libraryId={selectedLibraryId}
          continueWatching={home?.continue_watching ?? []}
          recent={movies}
          collections={collectionsRail}
          card={card}
        />
      )}

      {section === "shows" && (
        <AllTitles
          kind="series"
          libraryId={selectedLibraryId}
          newest={series}
          card={card}
          empty={<EmptyState icon={Tv} title="No shows" />}
          testid="shows-grid"
        />
      )}

      {section === "collections" && <CollectionsView choices={[...movies, ...series]} />}

      {section === "podcasts" && (
        <AllTitles
          kind="podcast_episode"
          libraryId={selectedLibraryId}
          newest={videoPodcasts}
          card={card}
          empty={<EmptyState icon={Mic} title="No video podcasts" />}
          testid="watch-video-podcasts-section"
        />
      )}
    </div>
  );
}
