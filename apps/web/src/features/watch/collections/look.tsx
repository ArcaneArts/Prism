import { Layers } from "lucide-react";
import type { CollectionDto, MediaItemSummaryDto } from "@prism/api-client";
import { ArtworkImage, Collage, type CollageTile } from "@prism/ui";
import { artUrl } from "../../detail/parts";

/**
 * A collection's cover is drawn here from its first four posters rather than composed on the
 * server: the list already carries them (`cover`), so the collage follows every add, remove and
 * reorder with nothing to cache or invalidate. A chosen picture replaces it.
 */
export const coverTiles = (c: CollectionDto): CollageTile[] =>
  (c.cover ?? []).map((t) => ({ src: artUrl(t.poster_artifact_id), seed: t.title }));

export const itemTiles = (items: MediaItemSummaryDto[]): CollageTile[] =>
  items.slice(0, 4).map((i) => ({ src: artUrl(i.poster_artifact_id), seed: i.title }));

export const collectionImage = (c: CollectionDto) => artUrl(c.image_artifact_id);

/** An empty collection: its icon on a gradient of its color, or of a hue of its name. */
export function CollectionArt({ color }: { color?: string | null }) {
  const c = color ?? "#8b5cf6";
  return (
    <div
      className="grid size-full place-items-center"
      style={{ background: `linear-gradient(150deg, color-mix(in oklab, ${c} 70%, #000), color-mix(in oklab, ${c} 22%, #000))` }}
    >
      <Layers className="size-1/3" style={{ color: `color-mix(in oklab, ${c} 30%, #fff)` }} />
    </div>
  );
}

/** The cover as drawn in a frame: the picture, else the collage, else the color. */
export function CollectionCover({ collection, tiles }: { collection: CollectionDto; tiles: CollageTile[] }) {
  const image = collectionImage(collection);
  if (image) return <ArtworkImage src={image} alt="" className="size-full object-cover" />;
  return <Collage tiles={tiles} seed={collection.name} icon={Layers} empty={<CollectionArt color={collection.color} />} />;
}

export const titleCount = (n: number) => `${n} ${n === 1 ? "title" : "titles"}`;
