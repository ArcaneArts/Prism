import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CollectionDto, MediaItemSummaryDto } from "@prism/api-client";
import { ArrowLeft, Clapperboard, Film, Home, Layers, LogOut, Play, RotateCcw, Tv } from "lucide-react";
import { ArtworkImage, ArtPlaceholder, Badge, Button, EmptyState, List, ListRow, PosterCard, ProgressiveBlur, Skeleton, cn } from "@prism/ui";
import { MorePages } from "../../components/MorePages";
import { VideoPlayerModal } from "../../components/VideoPlayerModal";
import { EffectsProvider } from "../../effects";
import { artUrl, inProgress, runtime } from "../detail/parts";
import { episodeCard, episodeCode } from "../detail/VideoPages";
import { useShow } from "../detail/useShow";
import { accentFor, applyAccent } from "../../lib/navigation";
import { useCollection, useCollections, useItemDetail, useMovies, useWatchHome, useWatchItems } from "../../lib/queries";
import { prismClient, useAuthStore } from "../../lib/store";
import { TvAuthScreen } from "./TvAuthScreen";
import { focusOnTv } from "./tvMode";
import { useSpatialNav } from "./useSpatialNav";

type TvSection = "home" | "movies" | "shows" | "collections";

const TV_FOCUS_RING =
  "transition-transform duration-200 focus-visible:scale-105 focus-visible:outline-none focus-visible:ring-4 focus-visible:ring-primary";

function TvCard({
  item,
  onOpen,
  testid,
  autoFocus,
}: {
  item: MediaItemSummaryDto;
  onOpen: (item: MediaItemSummaryDto) => void;
  testid: string;
  autoFocus?: boolean;
}) {
  const pct = item.progress && !item.progress.completed ? item.progress.percent_complete : 0;
  return (
    <div
      className={cn(
        "w-48 shrink-0 sm:w-56 [&_button]:transition-transform [&_button]:duration-200 [&_button:focus-visible]:scale-[1.04] [&_button:focus-visible]:ring-4 [&_button:focus-visible]:ring-primary",
        // 10-foot screens have no pointer hover: always unfold the year/subtitle line.
        "[&_[data-card-details]]:!grid-rows-[1fr] [&_[data-card-details]>div>div]:!translate-y-0 [&_[data-card-details]>div>div]:!opacity-100",
      )}
    >
      <PosterCard
        {...(item.item_kind === "episode"
          ? episodeCard(item)
          : { title: item.title, subtitle: item.year ? String(item.year) : item.subtitle ?? undefined })}
        meta={runtime(item.duration_ms) ?? undefined}
        art={artUrl(item.poster_artifact_id)}
        placeholderIcon={item.item_kind === "series" ? Tv : Film}
        progress={pct}
        onClick={() => onOpen(item)}
        testid={testid}
        dataset={autoFocus ? { "tv-autofocus": "true" } : undefined}
      />
    </div>
  );
}

function TvShelf({ title, testid, children }: { title: string; testid: string; children: React.ReactNode }) {
  return (
    <section className="space-y-4" data-testid={testid}>
      <h2 className="text-2xl font-semibold tracking-tight">{title}</h2>
      <div className="flex gap-5 overflow-x-auto py-3 pl-2 pr-8 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        {children}
      </div>
    </section>
  );
}

function TvDetail({
  item,
  onPlay,
  onBack,
}: {
  item: MediaItemSummaryDto;
  onPlay: (req: { id: string; title: string; startPositionMs?: number }) => void;
  onBack: () => void;
}) {
  const detail = useItemDetail(item.id).data;
  const isShow = item.item_kind === "series";
  const { seasons, seasonId: activeSeason, episodes = [], next: targetEp, pickSeason } = useShow(isShow ? item.id : null, detail);

  const resume = inProgress(item);
  const backdrop = artUrl(item.backdrop_artifact_id ?? item.poster_artifact_id);

  return (
    <div className="min-h-dvh space-y-10 pb-16" data-testid="tv-detail">
      <div className="relative overflow-hidden px-12 pb-12 pt-10">
        {backdrop && (
          <>
            <ArtworkImage src={backdrop} alt="" className="pointer-events-none absolute inset-0 h-full w-full object-cover opacity-35" />
            <ProgressiveBlur
              direction="up"
              className="absolute inset-x-0 bottom-0 h-64"
              tint="color-mix(in oklab, var(--color-background) 92%, transparent)"
            />
          </>
        )}
        <div className="relative space-y-6">
          <Button
            size="lg"
            variant="secondary"
            onClick={onBack}
            className={TV_FOCUS_RING}
            data-testid="tv-back-btn"
          >
            <ArrowLeft className="size-5" />
            Back
          </Button>

          <div className="max-w-3xl space-y-4">
            <div className="flex flex-wrap items-center gap-3 text-base text-muted-foreground">
              <Badge variant="secondary">{isShow ? "Series" : item.item_kind === "episode" ? "Episode" : "Movie"}</Badge>
              {item.year && <span>{item.year}</span>}
              {detail?.content_rating && <Badge variant="outline">{detail.content_rating}</Badge>}
              {runtime(item.duration_ms) && <span>{runtime(item.duration_ms)}</span>}
              {detail?.genres.length ? <span>{detail.genres.slice(0, 3).join(" · ")}</span> : null}
            </div>
            <h1 className="text-5xl font-bold tracking-tight" data-testid="tv-detail-title">
              {item.title}
            </h1>
            {item.overview && <p className="line-clamp-4 text-lg leading-relaxed text-muted-foreground">{item.overview}</p>}
          </div>

          <div className="flex flex-wrap items-center gap-4 pt-2">
            {(!isShow || targetEp) && (
              <Button
                ref={focusOnTv}
                size="lg"
                className={cn("h-14 rounded-full px-8 text-lg font-semibold", TV_FOCUS_RING)}
                data-tv-autofocus
                data-testid="tv-play-btn"
                onClick={() => {
                  if (isShow && targetEp) {
                    onPlay({
                      id: targetEp.id,
                      title: `${item.title} · ${episodeCode(targetEp)}`,
                      startPositionMs: inProgress(targetEp) ? targetEp.progress?.position_ms : 0,
                    });
                  } else {
                    onPlay({
                      id: item.id,
                      title: item.title,
                      startPositionMs: resume ? item.progress?.position_ms : 0,
                    });
                  }
                }}
              >
                <Play className="size-6 fill-current" />
                {isShow && targetEp
                  ? `Play ${episodeCode(targetEp)}`
                  : resume
                    ? "Resume"
                    : "Play"}
              </Button>
            )}
            {!isShow && resume && (
              <Button
                size="lg"
                variant="outline"
                className={cn("h-14 rounded-full px-6 text-base", TV_FOCUS_RING)}
                data-testid="tv-restart-btn"
                onClick={() => onPlay({ id: item.id, title: item.title, startPositionMs: 0 })}
              >
                <RotateCcw className="size-5" />
                Start over
              </Button>
            )}
          </div>
        </div>
      </div>

      {isShow && (seasons.length > 0 || episodes.length > 0) && (
        <div className="space-y-6 px-12">
          {seasons.length > 1 && (
            <div className="flex flex-wrap gap-3">
              {seasons.map((s) => (
                <Button
                  key={s.id}
                  size="lg"
                  variant={s.id === activeSeason ? "default" : "secondary"}
                  onClick={() => pickSeason(s.id)}
                  className={TV_FOCUS_RING}
                  data-testid={`tv-season-${s.season_number ?? s.title}`}
                >
                  {s.title}
                </Button>
              ))}
            </div>
          )}
          <List title="Episodes">
            {episodes.map((ep) => (
              <ListRow
                key={ep.id}
                icon={Play}
                className="min-h-16 text-base focus-visible:ring-4 focus-visible:ring-primary"
                title={`${episodeCode(ep)} · ${ep.title}`}
                detail={[runtime(ep.duration_ms), ep.overview].filter(Boolean).join(" — ")}
                onClick={() =>
                  onPlay({
                    id: ep.id,
                    title: `${item.title} · ${episodeCode(ep)}`,
                    startPositionMs: inProgress(ep) ? ep.progress?.position_ms : 0,
                  })
                }
                data-testid={`tv-episode-${episodeCode(ep)}`}
              />
            ))}
          </List>
        </div>
      )}
    </div>
  );
}

function TvCollectionDetail({
  collection,
  hidden,
  onOpenItem,
  onBack,
}: {
  collection: CollectionDto;
  hidden: boolean;
  onOpenItem: (item: MediaItemSummaryDto) => void;
  onBack: () => void;
}) {
  const full = useCollection(collection.id).data;
  const items = full?.items ?? [];
  return (
    <div className="min-h-dvh space-y-8 px-12 py-10" hidden={hidden} data-testid="tv-collection-detail">
      <div className="flex items-center gap-4">
        <Button size="lg" variant="secondary" onClick={onBack} className={TV_FOCUS_RING} data-tv-autofocus data-testid="tv-back-btn">
          <ArrowLeft className="size-5" />
          Back
        </Button>
        <h1 className="text-4xl font-bold tracking-tight">{collection.name}</h1>
      </div>
      <div className="flex flex-wrap gap-6">
        {items.map((it) => (
          <TvCard key={it.id} item={it} onOpen={onOpenItem} testid={`tv-card-${it.title}`} />
        ))}
      </div>
    </div>
  );
}

/** 10-foot living-room web app (`?tv=1` and Android TV Leanback). */
export function TvApp() {
  const { accessToken, user } = useAuthStore();
  const signedIn = Boolean(accessToken && user);

  useEffect(() => {
    document.documentElement.dataset.tv = "true";
    applyAccent(accentFor("watch"));
    return () => {
      delete document.documentElement.dataset.tv;
    };
  }, []);

  useSpatialNav({
    enabled: !signedIn,
    scopeSelector: '[data-testid="tv-auth-screen"]',
  });

  if (!signedIn) {
    return (
      <EffectsProvider paused={false}>
        <TvAuthScreen />
      </EffectsProvider>
    );
  }
  return <TvSignedIn />;
}

function TvSignedIn() {
  const { user, signOut } = useAuthStore();
  const [section, setSection] = useState<TvSection>("home");
  const [selectedItem, setSelectedItem] = useState<MediaItemSummaryDto | null>(null);
  const [selectedCollection, setSelectedCollection] = useState<CollectionDto | null>(null);
  const [playing, setPlaying] = useState<{ id: string; title: string; startPositionMs?: number } | null>(null);

  // What a page covers stays mounted (hidden), and going back returns to its card and scroll place.
  const depth = (selectedCollection ? 1 : 0) + (selectedItem ? 1 : 0);
  const places = useRef<{ card: Element | null; y: number }[]>([]);
  const leave = () => {
    places.current[depth] = { card: document.activeElement, y: window.scrollY };
  };
  const openItem = (item: MediaItemSummaryDto) => {
    leave();
    setSelectedItem(item);
  };
  const openCollection = (collection: CollectionDto) => {
    leave();
    setSelectedCollection(collection);
  };
  useLayoutEffect(() => {
    const place = places.current[depth];
    places.current.length = depth;
    window.scrollTo({ top: place?.y ?? 0 });
    if (place?.card instanceof HTMLElement) place.card.focus({ preventScroll: true });
  }, [depth]);

  const scopeSelector = playing
    ? '[data-testid="video-player-modal"]'
    : selectedItem
      ? '[data-testid="tv-detail"]'
      : selectedCollection
        ? '[data-testid="tv-collection-detail"]'
        : '[data-testid="tv-shell"]';

  useSpatialNav({
    enabled: true,
    scopeSelector,
    scopeKey: playing?.id,
    onBack: () => {
      if (playing) {
        setPlaying(null);
        return true;
      }
      if (selectedItem) {
        setSelectedItem(null);
        return true;
      }
      if (selectedCollection) {
        setSelectedCollection(null);
        return true;
      }
      if (section !== "home") {
        setSection("home");
        return true;
      }
      return false;
    },
  });

  const homeQuery = useWatchHome(null);
  const moviesQuery = useMovies({ sort: "title", order: "asc", unwatched: false, genre: null, decade: null });
  const showsQuery = useWatchItems("series", null, section === "shows");
  const collectionsQuery = useCollections(true);

  const home = homeQuery.data;
  const continueItems = [...(home?.continue_watching ?? []), ...(home?.up_next ?? [])].filter(
    (it, idx, arr) => arr.findIndex((x) => x.id === it.id) === idx,
  );
  const movies = moviesQuery.data?.pages.flatMap((p) => p.items) ?? home?.recent_movies ?? [];
  const newShows = home?.recent_series ?? [];
  const shows = showsQuery.data ?? newShows;
  const collections = collectionsQuery.data ?? home?.collections ?? [];

  const navItems: { id: TvSection; label: string; icon: typeof Home }[] = [
    { id: "home", label: "Home", icon: Home },
    { id: "movies", label: "Movies", icon: Clapperboard },
    { id: "shows", label: "Shows", icon: Tv },
    { id: "collections", label: "Collections", icon: Layers },
  ];

  return (
    <EffectsProvider paused={Boolean(playing)} accentHex={accentFor("watch").color}>
      <div className="min-h-dvh bg-background text-foreground">
        {selectedItem && <TvDetail item={selectedItem} onPlay={setPlaying} onBack={() => setSelectedItem(null)} />}
        {selectedCollection && (
          <TvCollectionDetail
            collection={selectedCollection}
            hidden={Boolean(selectedItem)}
            onOpenItem={openItem}
            onBack={() => setSelectedCollection(null)}
          />
        )}
        <div className="space-y-10 px-12 py-8" hidden={depth > 0} data-testid="tv-shell">
          <header className="flex items-center justify-between gap-6">
            <nav className="flex items-center gap-3" aria-label="TV navigation">
              {navItems.map((n, idx) => {
                const Icon = n.icon;
                const active = section === n.id;
                return (
                  <Button
                    key={n.id}
                    size="lg"
                    variant={active ? "default" : "ghost"}
                    onClick={() => setSection(n.id)}
                    className={cn("h-12 rounded-full px-6 text-base font-semibold", TV_FOCUS_RING)}
                    data-tv-autofocus={idx === 0 ? "true" : undefined}
                    data-testid={`tv-nav-${n.id}`}
                  >
                    <Icon className="size-5" />
                    {n.label}
                  </Button>
                );
              })}
            </nav>
            <div className="flex items-center gap-4">
              <span className="text-base font-medium text-muted-foreground" data-testid="tv-user-badge">
                {user?.display_name}
              </span>
              <Button
                size="lg"
                variant="ghost"
                className={cn("h-12 rounded-full px-5 text-base", TV_FOCUS_RING)}
                data-testid="tv-sign-out"
                onClick={() => void signOut()}
              >
                <LogOut className="size-5" />
                Sign out
              </Button>
            </div>
          </header>

          {!home ? (
            <div className="space-y-6">
              <Skeleton className="h-64 rounded-3xl" />
              <Skeleton className="h-56 rounded-2xl" />
            </div>
          ) : section === "home" ? (
            <div className="space-y-10" data-testid="tv-home">
              {home.featured && (
                <div
                  className="relative flex min-h-72 items-end overflow-hidden rounded-3xl bg-card p-8 shadow-xl ring-1 ring-wash/10"
                  data-testid="tv-hero"
                >
                  {artUrl(home.featured.backdrop_artifact_id ?? home.featured.poster_artifact_id) ? (
                    <ArtworkImage
                      src={artUrl(home.featured.backdrop_artifact_id ?? home.featured.poster_artifact_id)!}
                      alt=""
                      className="pointer-events-none absolute inset-0 h-full w-full object-cover opacity-45"
                    />
                  ) : (
                    <div className="pointer-events-none absolute inset-0 opacity-30">
                      <ArtPlaceholder seed={home.featured.title} icon={Film} />
                    </div>
                  )}
                  <ProgressiveBlur
                    direction="up"
                    className="absolute inset-x-0 bottom-0 h-56"
                    tint="color-mix(in oklab, var(--color-background) 85%, transparent)"
                  />
                  <div className="relative max-w-2xl space-y-4">
                    <h2 className="text-4xl font-bold tracking-tight">{home.featured.title}</h2>
                    {home.featured.overview && (
                      <p className="line-clamp-2 text-base text-muted-foreground">{home.featured.overview}</p>
                    )}
                    <Button
                      size="lg"
                      className={cn("h-12 rounded-full px-7 text-base font-semibold", TV_FOCUS_RING)}
                      onClick={() => openItem(home.featured!)}
                      data-testid="tv-hero-open"
                    >
                      <Play className="size-5 fill-current" />
                      Open
                    </Button>
                  </div>
                </div>
              )}

              {continueItems.length > 0 && (
                <TvShelf title="Continue watching" testid="tv-row-continue">
                  {continueItems.map((it) => (
                    <TvCard key={it.id} item={it} onOpen={openItem} testid={`tv-continue-${it.title}`} />
                  ))}
                </TvShelf>
              )}

              {home.recent_movies.length > 0 && (
                <TvShelf title="Movies" testid="tv-row-movies">
                  {home.recent_movies.map((it) => (
                    <TvCard key={it.id} item={it} onOpen={openItem} testid={`tv-card-${it.title}`} />
                  ))}
                </TvShelf>
              )}

              {newShows.length > 0 && (
                <TvShelf title="Shows" testid="tv-row-shows">
                  {newShows.map((it) => (
                    <TvCard key={it.id} item={it} onOpen={openItem} testid={`tv-card-${it.title}`} />
                  ))}
                </TvShelf>
              )}

              {collections.length > 0 && (
                <TvShelf title="Collections" testid="tv-row-collections">
                  {collections.map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      onClick={() => openCollection(c)}
                      className={cn(
                        "flex h-40 w-64 shrink-0 flex-col justify-end rounded-2xl bg-card p-5 text-left shadow-lg ring-1 ring-wash/10",
                        TV_FOCUS_RING,
                      )}
                      data-testid={`tv-collection-${c.name}`}
                    >
                      <span className="truncate text-xl font-semibold">{c.name}</span>
                      <span className="text-sm text-muted-foreground">{c.item_count} titles</span>
                    </button>
                  ))}
                </TvShelf>
              )}

              {continueItems.length === 0 && home.recent_movies.length === 0 && newShows.length === 0 && (
                <EmptyState icon={Tv} title="Nothing in Watch yet" testid="tv-empty" />
              )}
            </div>
          ) : section === "movies" ? (
            <div className="flex flex-wrap gap-6" data-testid="tv-movies-grid">
              {movies.map((it) => (
                <TvCard key={it.id} item={it} onOpen={openItem} testid={`tv-card-${it.title}`} />
              ))}
              <MorePages list={moviesQuery} />
            </div>
          ) : section === "shows" ? (
            <div className="flex flex-wrap gap-6" data-testid="tv-shows-grid">
              {shows.map((it) => (
                <TvCard key={it.id} item={it} onOpen={openItem} testid={`tv-card-${it.title}`} />
              ))}
              <MorePages list={showsQuery} />
            </div>
          ) : (
            <div className="flex flex-wrap gap-6" data-testid="tv-collections-grid">
              {collections.map((c) => (
                <button
                  key={c.id}
                  type="button"
                  onClick={() => openCollection(c)}
                  className={cn(
                    "flex h-44 w-72 flex-col justify-end rounded-2xl bg-card p-6 text-left shadow-lg ring-1 ring-wash/10",
                    TV_FOCUS_RING,
                  )}
                  data-testid={`tv-collection-${c.name}`}
                >
                  <span className="truncate text-xl font-semibold">{c.name}</span>
                  <span className="text-sm text-muted-foreground">{c.item_count} titles</span>
                </button>
              ))}
            </div>
          )}
        </div>

        {playing && (
          <VideoPlayerModal
            key={playing.id}
            itemId={playing.id}
            title={playing.title}
            startPositionMs={playing.startPositionMs}
            onPlayNext={setPlaying}
            onClose={() => setPlaying(null)}
          />
        )}
      </div>
    </EffectsProvider>
  );
}
