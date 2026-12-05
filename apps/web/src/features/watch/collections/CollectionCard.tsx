import { Layers } from "lucide-react";
import type { CollectionDto } from "@prism/api-client";
import { PosterCard } from "@prism/ui";
import { openCollection } from "../../../lib/detailStore";
import { CollectionArt, collectionImage, coverTiles, titleCount } from "./look";

/** A collection: its picture or the 2x2 collage of its first four posters, its name and size. */
export function CollectionCard({ collection: c }: { collection: CollectionDto }) {
  return (
    <PosterCard
      title={c.name}
      subtitle={titleCount(c.item_count)}
      meta={c.kind === "manual" ? (c.owner_name ?? undefined) : "Series"}
      art={collectionImage(c)}
      collage={coverTiles(c)}
      placeholder={<CollectionArt color={c.color} />}
      placeholderIcon={Layers}
      playable={false}
      onClick={() => openCollection(c.id)}
      testid={`collection-card-${c.name}`}
      dataset={{ count: c.item_count, kind: c.kind }}
    />
  );
}
