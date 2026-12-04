import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Layers, Play, Plus, Trash2, X } from "lucide-react";
import type { CollectionDto, MediaItemSummaryDto } from "@prism/api-client";
import { Badge, Button, Card, Input } from "@prism/ui";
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

/** Collections / Box Sets swimlane, its detail sheet, and the "New collection" dialog. */
export function CollectionsRow({ collections, movies, canEdit, onPlay, onOpenSeries }: CollectionsRowProps) {
  const [openId, setOpenId] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  if (collections.length === 0 && !canEdit) return null;

  return (
    <section className="space-y-3" data-testid="collections-row">
      <div className="flex items-center justify-between">
        <h2 className="text-lg font-semibold">Collections</h2>
        {canEdit && movies.length > 0 && (
          <Button size="sm" variant="outline" onClick={() => setCreating(true)} data-testid="new-collection-btn">
            <Plus className="h-4 w-4" /> New collection
          </Button>
        )}
      </div>
      {collections.length > 0 && (
        <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
          {collections.map((c) => (
            <button
              key={c.id}
              type="button"
              onClick={() => setOpenId(c.id)}
              data-testid={`collection-card-${c.name}`}
              data-count={c.item_count}
              className="text-left rounded-xl overflow-hidden border border-zinc-800 bg-zinc-900/70 hover:border-primary/70 transition-colors"
            >
              <div className="aspect-[2/3] w-full bg-gradient-to-br from-tint-950 to-zinc-900 flex items-center justify-center">
                {c.poster_artifact_id ? (
                  <img
                    src={prismClient.absoluteUrl(`/api/v1/artifacts/${c.poster_artifact_id}`)}
                    alt={c.name}
                    className="h-full w-full object-cover"
                  />
                ) : (
                  <Layers className="h-10 w-10 text-tint-300/60" />
                )}
              </div>
              <div className="p-2.5">
                <div className="text-sm font-medium truncate">{c.name}</div>
                <div className="text-xs text-muted-foreground flex items-center gap-1.5 mt-0.5">
                  {c.item_count} {c.item_count === 1 ? "title" : "titles"}
                  {c.kind === "tmdb" && <Badge variant="outline">TMDB</Badge>}
                </div>
              </div>
            </button>
          ))}
        </div>
      )}
      {openId && (
        <CollectionSheet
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

function CollectionSheet({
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
  const q = useQuery({ queryKey: ["collection", collectionId], queryFn: () => prismClient.getCollection(collectionId) });
  const [error, setError] = useState<string | null>(null);
  const detail = q.data;
  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/80 p-4 pt-[max(1rem,env(safe-area-inset-top))] pb-[max(1rem,env(safe-area-inset-bottom))] backdrop-blur-sm">
      <Card className="w-full max-w-2xl max-h-[85vh] flex flex-col overflow-hidden bg-zinc-950 border-zinc-800" data-testid="collection-modal">
        <div className="flex items-center justify-between border-b border-border p-4">
          <div className="min-w-0">
            <h3 className="text-lg font-bold truncate">{detail?.collection.name ?? "Collection"}</h3>
            {detail?.collection.overview && <p className="text-xs text-muted-foreground line-clamp-2">{detail.collection.overview}</p>}
          </div>
          <div className="flex items-center gap-1">
            {canEdit && detail && detail.collection.kind === "manual" && (
              <Button
                variant="ghost"
                size="icon"
                title="Delete collection"
                data-testid="delete-collection-btn"
                onClick={async () => {
                  try {
                    await prismClient.deleteCollection(collectionId);
                    await qc.invalidateQueries({ queryKey: ["watch-home"] });
                    onClose();
                  } catch (err) {
                    setError(err instanceof Error ? err.message : "Could not delete the collection");
                  }
                }}
              >
                <Trash2 className="h-4 w-4" />
              </Button>
            )}
            <Button variant="ghost" size="icon" onClick={onClose} data-testid="close-collection-btn">
              <X className="h-4 w-4" />
            </Button>
          </div>
        </div>
        {error && <p className="px-4 pt-2 text-xs text-red-400">{error}</p>}
        <div className="flex-1 overflow-y-auto p-4 space-y-2">
          {q.isError && <p className="text-sm text-muted-foreground">This collection is not available.</p>}
          {detail?.items.map((item) => (
            <div
              key={item.id}
              className="flex items-center justify-between gap-3 rounded-lg border border-zinc-800 bg-zinc-900/60 p-3"
              data-testid={`collection-item-${item.title}`}
            >
              <div className="min-w-0">
                <div className="font-medium text-sm truncate">{item.title}</div>
                <div className="text-xs text-muted-foreground">{item.year ?? item.item_kind}</div>
              </div>
              <Button size="sm" onClick={() => onPlay(item)} data-testid={`collection-play-${item.title}`}>
                <Play className="h-3.5 w-3.5 fill-current" /> {item.item_kind === "series" ? "Open" : "Play"}
              </Button>
            </div>
          ))}
        </div>
      </Card>
    </div>
  );
}

function NewCollectionDialog({ movies, onClose }: { movies: MediaItemSummaryDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 pt-[max(1rem,env(safe-area-inset-top))] pb-[max(1rem,env(safe-area-inset-bottom))]">
      <Card className="w-full max-w-md p-5 space-y-3 bg-zinc-950 border-zinc-800" data-testid="new-collection-dialog">
        <h3 className="font-semibold">New collection</h3>
        <Input placeholder="Collection name" value={name} onChange={(e) => setName(e.target.value)} data-testid="new-collection-name" />
        <div className="max-h-60 overflow-y-auto space-y-1">
          {movies.map((m) => (
            <label key={m.id} className="flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={picked.includes(m.id)}
                onChange={(e) => setPicked((p) => (e.target.checked ? [...p, m.id] : p.filter((x) => x !== m.id)))}
                data-testid={`new-collection-item-${m.title}`}
              />
              {m.title} {m.year && <span className="text-xs text-muted-foreground">({m.year})</span>}
            </label>
          ))}
        </div>
        {error && <p className="text-xs text-red-400" data-testid="collection-error">{error}</p>}
        <div className="flex justify-end gap-2">
          <Button variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button
            size="sm"
            disabled={!name.trim() || picked.length === 0}
            data-testid="create-collection-btn"
            onClick={async () => {
              setError(null);
              try {
                await prismClient.createCollection({ name, overview: null, item_ids: picked });
                await qc.invalidateQueries({ queryKey: ["watch-home"] });
                onClose();
              } catch (err) {
                setError(err instanceof Error ? err.message : "Could not create the collection");
              }
            }}
          >
            Create
          </Button>
        </div>
      </Card>
    </div>
  );
}
