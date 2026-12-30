import { useState } from "react";
import { Layers, Plus } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { ActionButton, EmptyState, PageActions, Skeleton } from "@prism/ui";
import { useCollections } from "../../../lib/queries";
import { useCanCollect } from "./AddToCollection";
import { CatalogError } from "../CatalogError";
import { CollectionCard } from "./CollectionCard";
import { NewCollectionDialog } from "./NewCollectionDialog";

/** Watch → Collections: every collection on the server the viewer can see, and "New collection". */
export function CollectionsView({ choices }: { choices: MediaItemSummaryDto[] }) {
  const q = useCollections();
  const canCollect = useCanCollect();
  const [creating, setCreating] = useState(false);
  const collections = q.data;
  return (
    <section className="space-y-4" data-testid="collections-view">
      {canCollect && (
        <PageActions>
          <ActionButton icon={Plus} label="New collection" variant="outline" onClick={() => setCreating(true)} data-testid="new-collection-btn" />
        </PageActions>
      )}
      {!collections && q.isError ? (
        <CatalogError title="Couldn’t load collections" error={q.error} retry={() => void q.refetch()} />
      ) : !collections ? (
        <div className="grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6">
          {Array.from({ length: 6 }, (_, i) => (
            <Skeleton key={i} className="aspect-[2/3] rounded-xl" />
          ))}
        </div>
      ) : collections.length === 0 ? (
        <EmptyState icon={Layers} title="No collections yet">
          Group movies and shows from any library. Movie series show up here on their own.
        </EmptyState>
      ) : (
        <div className="prism-stagger grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6">
          {collections.map((c) => (
            <CollectionCard key={c.id} collection={c} />
          ))}
        </div>
      )}
      {creating && <NewCollectionDialog choices={choices} onClose={() => setCreating(false)} />}
    </section>
  );
}
