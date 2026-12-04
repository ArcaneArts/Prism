import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Layers, Play, Plus, Trash2 } from "lucide-react";
import type { MediaItemSummaryDto, CollectionDto } from "@prism/api-client";
import {
  ActionButton,
  Badge,
  Button,
  Checkbox,
  Dialog,
  Field,
  IconButton,
  Input,
  List,
  ListRow,
  MediaGrid,
  PageActions,
  PosterCard,
  SectionHeader,
} from "@prism/ui";
import { queryKeys, runAction, useCollection } from "../lib/queries";
import { prismClient } from "../lib/store";

interface CollectionsRowProps {
  collections: CollectionDto[];
  /** Movies offered when creating a collection. */
  movies: MediaItemSummaryDto[];
  /** Collections are created and edited from the main profile only. */
  canEdit: boolean;
  onPlay: (item: MediaItemSummaryDto) => void;
  onOpenSeries: (item: MediaItemSummaryDto) => void;
}

const artUrl = (id?: string | null) => (id ? prismClient.absoluteUrl(`/api/v1/artifacts/${id}`) : null);

/** Collections / box sets grid, its detail dialog, and the "New collection" dialog. */
export function CollectionsRow({ collections, movies, canEdit, onPlay, onOpenSeries }: CollectionsRowProps) {
  const [openId, setOpenId] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const canCreate = canEdit && movies.length > 0;
  if (collections.length === 0 && !canCreate) return null;

  return (
    <section className="space-y-3" data-testid="collections-row">
      {canCreate && (
        <PageActions>
          <ActionButton icon={Plus} label="New collection" variant="outline" onClick={() => setCreating(true)} data-testid="new-collection-btn" />
        </PageActions>
      )}
      {collections.length > 0 && (
        <>
          <SectionHeader title="Collections" />
          <MediaGrid className="prism-stagger">
            {collections.map((c) => (
              <PosterCard
                key={c.id}
                title={c.name}
                art={artUrl(c.poster_artifact_id)}
                placeholderIcon={Layers}
                playable={false}
                subtitle={`${c.item_count} ${c.item_count === 1 ? "title" : "titles"}`}
                badge={c.kind === "tmdb" ? <Badge variant="secondary">TMDB</Badge> : undefined}
                onClick={() => setOpenId(c.id)}
                testid={`collection-card-${c.name}`}
                dataset={{ count: c.item_count }}
              />
            ))}
          </MediaGrid>
        </>
      )}
      {openId && (
        <CollectionDialog
          collectionId={openId}
          canEdit={canEdit}
          onClose={() => setOpenId(null)}
          onPlay={(item) => {
            setOpenId(null);
            if (item.item_kind === "series") onOpenSeries(item);
            else onPlay(item);
          }}
        />
      )}
      {creating && <NewCollectionDialog movies={movies} onClose={() => setCreating(false)} />}
    </section>
  );
}

function CollectionDialog({
  collectionId,
  canEdit,
  onClose,
  onPlay,
}: {
  collectionId: string;
  canEdit: boolean;
  onClose: () => void;
  onPlay: (item: MediaItemSummaryDto) => void;
}) {
  const qc = useQueryClient();
  const q = useCollection(collectionId);
  const [error, setError] = useState<string | null>(null);
  const detail = q.data;
  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      title={detail?.collection.name ?? "Collection"}
      closeTestId="close-collection-btn"
      error={error}
      data-testid="collection-modal"
      headerActions={
        canEdit &&
        detail?.collection.kind === "manual" && (
          <IconButton
            icon={Trash2}
            label="Delete collection"
            size="sm"
            data-testid="delete-collection-btn"
            onClick={() =>
              void runAction(() => prismClient.deleteCollection(collectionId), {
                setError,
                onSuccess: async () => {
                  await qc.invalidateQueries({ queryKey: queryKeys.watchHomeAll() });
                  onClose();
                },
              })
            }
          />
        )
      }
    >
      {detail?.collection.overview && <p className="text-sm text-muted-foreground">{detail.collection.overview}</p>}
      {q.isError && <p className="text-sm text-muted-foreground">This collection is not available.</p>}
      {detail && (
        <List>
          {detail.items.map((item) => (
            <ListRow
              key={item.id}
              title={item.title}
              detail={item.year ?? item.item_kind}
              data-testid={`collection-item-${item.title}`}
              trailing={
                <Button size="sm" onClick={() => onPlay(item)} data-testid={`collection-play-${item.title}`}>
                  <Play className="h-3.5 w-3.5 fill-current" /> {item.item_kind === "series" ? "Open" : "Play"}
                </Button>
              }
            />
          ))}
        </List>
      )}
    </Dialog>
  );
}

function NewCollectionDialog({ movies, onClose }: { movies: MediaItemSummaryDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  return (
    <Dialog
      open
      onClose={onClose}
      title="New collection"
      error={error}
      errorTestId="collection-error"
      data-testid="new-collection-dialog"
      onSubmit={async () => {
        await runAction(
          () => prismClient.createCollection({ name: name.trim(), overview: null, item_ids: picked }),
          {
            setError,
            onSuccess: async () => {
              await qc.invalidateQueries({ queryKey: queryKeys.watchHomeAll() });
              onClose();
            },
          }
        );
      }}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={!name.trim() || picked.length === 0} data-testid="create-collection-btn">
            Create
          </Button>
        </>
      }
    >
      <Field label="Name">
        <Input value={name} onChange={(e) => setName(e.target.value)} data-testid="new-collection-name" />
      </Field>
      <div className="space-y-1.5">
        <span className="text-xs font-medium text-muted-foreground">Movies</span>
        <List className="max-h-64 overflow-y-auto">
          {movies.map((m) => (
            <div key={m.id} className="px-3 py-2">
              <Checkbox
                className="w-full"
                checked={picked.includes(m.id)}
                onChange={(e) => setPicked((p) => (e.target.checked ? [...p, m.id] : p.filter((x) => x !== m.id)))}
                data-testid={`new-collection-item-${m.title}`}
                label={
                  <>
                    {m.title} {m.year && <span className="text-xs text-muted-foreground">({m.year})</span>}
                  </>
                }
              />
            </div>
          ))}
        </List>
      </div>
    </Dialog>
  );
}
