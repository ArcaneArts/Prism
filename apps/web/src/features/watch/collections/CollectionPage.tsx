import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, ArrowUpDown, Check, Film, GripVertical, Layers, Pencil, Trash2, Tv, X } from "lucide-react";
import type { CollectionDto, MediaItemSummaryDto } from "@prism/api-client";
import { ArtworkImage, EmptyState, Field, IconButton, List, ListRow, PosterCard, Textarea, cn, toast } from "@prism/ui";
import { AppearanceDialog } from "../../../components/AppearanceDialog";
import { goBack, openTitle } from "../../../lib/detailStore";
import { invalidateCollections, runAction, useCollection } from "../../../lib/queries";
import { resumeShare } from "../../../lib/resume";
import { prismClient } from "../../../lib/store";
import { RemoveDialog } from "../../admin/shared";
import { DetailFrame, DetailHero, HeroSkeleton } from "../../detail/DetailHero";
import { DetailBody, DetailSection, HeroIconButton, PlayButton, artUrl, inProgress, nextUp, type PlayVideo } from "../../detail/parts";
import { CollectionArt, CollectionCover, collectionImage, itemTiles, titleCount } from "./look";

type Open = "edit" | "remove" | null;

/**
 * A collection's page, in its color (chosen, else its picture's or first poster's): its titles in
 * order, and for its owner or an admin, editing, arranging and deleting.
 */
export function CollectionPage({ id, onPlayVideo }: { id: string; onPlayVideo: PlayVideo }) {
  const q = useCollection(id);
  if (q.isError) return <EmptyState icon={Layers} title="This collection is gone" className="py-24" />;
  if (!q.data) return <HeroSkeleton />;
  return <CollectionView collection={q.data.collection} items={q.data.items} onPlayVideo={onPlayVideo} />;
}

/** "1999–2004", or one year. */
function yearSpan(items: MediaItemSummaryDto[]): string | null {
  const years = items.map((i) => i.year).filter((y): y is number => typeof y === "number");
  if (years.length === 0) return null;
  const lo = Math.min(...years);
  const hi = Math.max(...years);
  return lo === hi ? String(lo) : `${lo}–${hi}`;
}

function CollectionView({ collection: c, items, onPlayVideo }: { collection: CollectionDto; items: MediaItemSummaryDto[]; onPlayVideo: PlayVideo }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState<Open>(null);
  const [arranging, setArranging] = useState(false);
  const image = collectionImage(c);
  const tiles = itemTiles(items);
  const canEdit = Boolean(c.can_edit);
  const playable = items.filter((i) => i.item_kind !== "series");
  const next = nextUp(playable);

  const play = (item: MediaItemSummaryDto) =>
    onPlayVideo({ id: item.id, title: item.title, startPositionMs: inProgress(item) ? item.progress?.position_ms : 0 });

  return (
    <DetailFrame accentFrom={image ?? tiles[0]?.src ?? null} color={c.color} testid="collection-page">
      <DetailHero
        kicker={c.kind === "manual" ? "Collection" : "Movie series"}
        title={c.name}
        cover={image}
        coverShape="poster"
        placeholder={<Collage4 collection={c} items={items} />}
        byline={c.owner_name ? <span className="text-sm text-muted-foreground">by {c.owner_name}</span> : undefined}
        meta={[titleCount(items.length), yearSpan(items)]}
        overview={c.overview}
        actions={
          <>
            {next ? (
              <PlayButton label={inProgress(next) ? "Resume" : "Play"} onClick={() => play(next)} />
            ) : (
              items[0] && <PlayButton label="Open" icon={Tv} onClick={() => openTitle(items[0]!)} />
            )}
            {canEdit && (
              <>
                <HeroIconButton icon={Pencil} label="Edit" onClick={() => setOpen("edit")} testid="collection-edit" />
                {items.length > 0 && (
                  <HeroIconButton
                    icon={arranging ? Check : ArrowUpDown}
                    label={arranging ? "Done" : "Arrange"}
                    onClick={() => setArranging((a) => !a)}
                    testid="collection-arrange"
                  />
                )}
                <HeroIconButton icon={Trash2} label="Delete" onClick={() => setOpen("remove")} testid="delete-collection-btn" />
              </>
            )}
          </>
        }
      />
      <DetailBody>
        <DetailSection title="Titles" testid="collection-items">
          {items.length === 0 ? (
            <EmptyState icon={Layers} title="Nothing here yet" className="py-10">
              Add movies and shows from their pages.
            </EmptyState>
          ) : arranging ? (
            <Arrange collection={c} items={items} />
          ) : (
            <div className="prism-stagger grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6">
              {items.map((item) => (
                <PosterCard
                  key={item.id}
                  title={item.title}
                  subtitle={item.year ?? (item.item_kind === "series" ? "Series" : undefined)}
                  meta={item.rating_community ? `★ ${item.rating_community.toFixed(1)}` : undefined}
                  art={artUrl(item.poster_artifact_id)}
                  placeholderIcon={item.item_kind === "series" ? Tv : Film}
                  progress={resumeShare(item)}
                  onClick={() => openTitle(item)}
                  playable={item.item_kind !== "series"}
                  onPlay={item.item_kind === "series" ? undefined : () => play(item)}
                  testid={`collection-item-${item.title}`}
                />
              ))}
            </div>
          )}
        </DetailSection>
      </DetailBody>

      {open === "edit" && <EditCollectionDialog collection={c} items={items} onClose={() => setOpen(null)} />}
      {open === "remove" && (
        <RemoveDialog
          title={`Delete ${c.name}?`}
          testid="collection-remove"
          onClose={() => setOpen(null)}
          remove={async () => {
            await prismClient.deleteCollection(c.id);
            goBack();
            await invalidateCollections(qc);
            toast(`${c.name} deleted`);
          }}
        >
          <p>
            The collection goes away for everyone. Its titles stay in their libraries.
            {c.kind !== "manual" && " Prism made this one from a movie series and won't make it again."}
          </p>
        </RemoveDialog>
      )}
    </DetailFrame>
  );
}

/** The hero's cover with no picture: the first four posters, or the collection's color. */
function Collage4({ collection, items }: { collection: CollectionDto; items: MediaItemSummaryDto[] }) {
  return <CollectionCover collection={{ ...collection, image_artifact_id: null }} tiles={itemTiles(items)} />;
}

/**
 * Arranging: rows that drag into place on desktop, with up and down buttons for touch and the
 * keyboard, and a remove button. Each move saves at once.
 */
function Arrange({ collection: c, items }: { collection: CollectionDto; items: MediaItemSummaryDto[] }) {
  const qc = useQueryClient();
  const [order, setOrder] = useState(items);
  const [dragging, setDragging] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const saved = useRef(items.map((i) => i.id).join());
  useEffect(() => {
    // A refetch (someone else's edit, or ours landing) resets the local order.
    const ids = items.map((i) => i.id).join();
    if (ids !== saved.current) {
      saved.current = ids;
      setOrder(items);
    }
  }, [items]);

  const save = async (next: MediaItemSummaryDto[]) => {
    const prev = order;
    setOrder(next);
    saved.current = next.map((i) => i.id).join();
    await runAction(() => prismClient.reorderCollection(c.id, next.map((i) => i.id)), {
      onSuccess: async () => {
        await invalidateCollections(qc, c.id);
      },
    }).then((r) => {
      if (r === undefined) setOrder(prev);
    });
  };
  const move = (from: number, to: number) => {
    if (to < 0 || to >= order.length || from === to) return;
    const next = [...order];
    const [it] = next.splice(from, 1);
    next.splice(to, 0, it!);
    void save(next);
  };
  const remove = (item: MediaItemSummaryDto) =>
    void runAction(() => prismClient.removeCollectionItem(c.id, item.id), {
      onSuccess: async () => {
        setOrder((o) => o.filter((i) => i.id !== item.id));
        await invalidateCollections(qc, c.id);
      },
    });

  return (
    <List className="prism-stagger" data-testid="collection-arrange-list">
      {order.map((item, i) => (
        <ListRow
          key={item.id}
          draggable
          onDragStart={(e) => {
            setDragging(item.id);
            e.dataTransfer.effectAllowed = "move";
            e.dataTransfer.setData("text/plain", item.id);
          }}
          onDragOver={(e) => {
            if (!dragging) return;
            e.preventDefault();
            setOver(item.id);
          }}
          onDragLeave={() => setOver((o) => (o === item.id ? null : o))}
          onDrop={(e) => {
            e.preventDefault();
            const from = order.findIndex((x) => x.id === dragging);
            setDragging(null);
            setOver(null);
            if (from >= 0) move(from, i);
          }}
          onDragEnd={() => {
            setDragging(null);
            setOver(null);
          }}
          className={cn(dragging === item.id && "opacity-40", over === item.id && dragging !== item.id && "bg-wash/[0.06]")}
          leading={
            <div className="flex items-center gap-2">
              <GripVertical className="hidden h-4 w-4 cursor-grab text-muted-foreground md:block" aria-hidden />
              <div className="h-14 w-10 shrink-0 overflow-hidden rounded-md">
                <CollectionArtThumb item={item} />
              </div>
            </div>
          }
          title={item.title}
          detail={[item.year, item.item_kind === "series" ? "Series" : null].filter(Boolean).join(" · ") || undefined}
          data-testid={`collection-row-${item.title}`}
          trailing={
            <div className="flex items-center gap-1">
              <IconButton icon={ArrowUp} label={`Move ${item.title} up`} size="sm" disabled={i === 0} onClick={() => move(i, i - 1)} data-testid={`collection-up-${item.title}`} />
              <IconButton
                icon={ArrowDown}
                label={`Move ${item.title} down`}
                size="sm"
                disabled={i === order.length - 1}
                onClick={() => move(i, i + 1)}
                data-testid={`collection-down-${item.title}`}
              />
              <IconButton icon={X} label={`Remove ${item.title}`} size="sm" onClick={() => remove(item)} data-testid={`collection-remove-${item.title}`} />
            </div>
          }
        />
      ))}
    </List>
  );
}

function CollectionArtThumb({ item }: { item: MediaItemSummaryDto }) {
  const src = artUrl(item.poster_artifact_id);
  return src ? <ArtworkImage src={src} alt="" loading="lazy" className="size-full object-cover" /> : <CollectionArt />;
}

function EditCollectionDialog({ collection: c, items, onClose }: { collection: CollectionDto; items: MediaItemSummaryDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [overview, setOverview] = useState(c.overview ?? "");
  return (
    <AppearanceDialog
      title="Edit collection"
      nameLabel="Name"
      initial={{ name: c.name, picture: c.image_artifact_id ?? null, color: c.color ?? null }}
      preview={(p) => (
        <div className="aspect-[2/3] w-16 shrink-0 overflow-hidden rounded-lg ring-1 ring-wash/10">
          {p.src ? (
            <ArtworkImage src={p.src} alt="" className="size-full object-cover" />
          ) : (
            <CollectionCover collection={{ ...c, image_artifact_id: null, color: p.color }} tiles={itemTiles(items)} />
          )}
        </div>
      )}
      extra={
        <Field label="Description">
          <Textarea value={overview} onChange={(e) => setOverview(e.target.value)} rows={3} data-testid="collection-edit-overview" />
        </Field>
      }
      onSave={async (next) => {
        await prismClient.patchCollection(c.id, {
          name: next.name,
          overview: overview.trim() || null,
          image_artifact_id: next.picture,
          color: next.color,
        });
        await invalidateCollections(qc, c.id);
      }}
      onClose={onClose}
    />
  );
}
