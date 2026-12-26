import { Suspense } from "react";
import type { MediaItemDetailDto, MediaItemSummaryDto } from "@prism/api-client";
import type { DetailRoute } from "../../lib/detailStore";
import { lazyNamed } from "../../lib/lazy";
import { useItemDetail } from "../../lib/queries";
import { MyProfilePage } from "../account/MyProfilePage";
import { CollectionPage } from "../watch/collections/CollectionPage";
import { HeroSkeleton } from "./DetailHero";
import { AlbumPage, ArtistPage, AudiobookPage, GenrePage } from "./MusicPages";
import type { PlayVideo } from "./parts";
import { MoviePage, PodcastPage, PodcastShowPage, ShowPage } from "./VideoPages";

// Admin's library and user pages load with the rest of Admin, on first use.
const LibraryPage = lazyNamed(() => import("../admin/libraries/LibraryPage"), "LibraryPage");
const UserPage = lazyNamed(() => import("../admin/users/UserPage"), "UserPage");

/** Kinds whose page is their parent's: an episode opens its show, a track its album. */
const OPENS_PARENT = new Set(["episode", "season", "track", "podcast_episode"]);

/** The page for one stack entry. */
export function DetailPage({ route, onPlayVideo }: { route: DetailRoute; onPlayVideo: PlayVideo }) {
  if (route.kind === "artist") return <ArtistPage name={route.name} libraryId={route.libraryId} seed={route.seed} />;
  if (route.kind === "genre") return <GenrePage name={route.name} libraryId={route.libraryId} />;
  if (route.kind === "library" || route.kind === "user") {
    return (
      <Suspense fallback={null}>
        {route.kind === "library" ? <LibraryPage id={route.id} /> : <UserPage id={route.id} />}
      </Suspense>
    );
  }
  if (route.kind === "me") return <MyProfilePage />;
  if (route.kind === "collection") return <CollectionPage id={route.id} onPlayVideo={onPlayVideo} />;
  return <TitlePage id={route.id} seed={route.seed} onPlayVideo={onPlayVideo} />;
}

/** Climbs from an episode, season or track to the show, podcast or album that owns it. */
function TitlePage({ id, seed, onPlayVideo }: { id: string; seed?: MediaItemSummaryDto; onPlayVideo: PlayVideo }) {
  const own = useItemDetail(id).data;
  const ownKind = own?.summary.item_kind ?? seed?.item_kind;
  const parentId = ownKind && OPENS_PARENT.has(ownKind) ? (own?.summary.parent_id ?? seed?.parent_id ?? null) : null;
  const parent = useItemDetail(parentId).data;
  const grandId = parent?.summary.item_kind === "season" ? (parent.summary.parent_id ?? null) : null;
  const grand = useItemDetail(grandId).data;

  let root: MediaItemDetailDto | undefined;
  if (grandId) root = grand;
  else if (parentId) root = parent;
  else root = own;
  // The card's summary draws the page while its detail loads, when it is the page's own item.
  const item = root?.summary ?? (!parentId && seed ? seed : undefined);
  if (!item) return <HeroSkeleton />;
  const from = ownKind === "episode" ? { seasonId: parentId, episodeId: id } : ownKind === "season" ? { seasonId: id } : undefined;

  switch (item.item_kind) {
    case "series":
      return <ShowPage item={item} detail={root} from={from} onPlayVideo={onPlayVideo} />;
    case "podcast_show":
      return <PodcastPage item={item} detail={root} onPlayVideo={onPlayVideo} />;
    case "album":
      return <AlbumPage item={item} detail={root} />;
    case "audiobook":
      return <AudiobookPage item={item} detail={root} />;
    case "podcast_episode":
      // Episodes aren't filed under a show item; their show name gathers the rest.
      return <PodcastShowPage show={item.author_or_artist?.trim() || item.title} seed={item} onPlayVideo={onPlayVideo} />;
    default:
      return <MoviePage item={item} detail={root} onPlayVideo={onPlayVideo} />;
  }
}
