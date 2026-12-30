import { forwardRef, useState, type ComponentPropsWithoutRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Layers, Plus } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { IconButton, Menu, MenuItem, cn, toast } from "@prism/ui";
import { invalidateCollections, runAction, useCollections, useRestrictions } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { NewCollectionDialog } from "./NewCollectionDialog";

/** Collections are made and filled from an account's main profile. */
export function useCanCollect(): boolean {
  const r = useRestrictions();
  return r.isSuccess && !r.data.profile_id;
}

/**
 * "Add to collection": the collections the viewer may edit, then "New collection". `variant`
 * picks the trigger: a round glass button in a title's hero, or a small one in a card's corner.
 */
export function AddToCollection({ item, variant }: { item: MediaItemSummaryDto; variant: "hero" | "card" }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const canCollect = useCanCollect();
  const editable = (useCollections(open).data ?? []).filter((c) => c.can_edit);
  if (!canCollect) return null;
  return (
    <>
      <Menu
        align={variant === "hero" ? "start" : "end"}
        width={240}
        onOpenChange={setOpen}
        trigger={(props) =>
          variant === "hero" ? (
            <HeroTrigger {...props} />
          ) : (
            <IconButton
              {...props}
              icon={Layers}
              label="Add to collection"
              variant="secondary"
              className="h-7 w-7"
              data-watch-dialog-owner={creating ? "" : undefined}
              data-testid={`add-to-collection-${item.title}`}
            />
          )
        }
        data-testid="add-to-collection-menu"
      >
        {editable.map((c) => (
          <MenuItem
            key={c.id}
            icon={Layers}
            onSelect={() =>
              void runAction(() => prismClient.addCollectionItem(c.id, item.id), {
                onSuccess: async () => {
                  await invalidateCollections(qc, c.id);
                  toast(`Added to ${c.name}`);
                },
              })
            }
            data-testid={`add-to-collection-option-${c.name}`}
          >
            {c.name}
          </MenuItem>
        ))}
        <MenuItem icon={Plus} onSelect={() => setCreating(true)} data-testid="add-to-new-collection">
          New collection
        </MenuItem>
      </Menu>
      {creating && <NewCollectionDialog items={[item]} openAfter={false} onClose={() => setCreating(false)} />}
    </>
  );
}

/** Same look as the hero's other round buttons, with the menu's trigger props. */
const HeroTrigger = forwardRef<HTMLButtonElement, ComponentPropsWithoutRef<"button">>(function HeroTrigger({ className, ...props }, ref) {
  return (
    <button
      ref={ref}
      type="button"
      aria-label="Add to collection"
      title="Add to collection"
      data-testid="detail-add-to-collection"
      className={cn(
        "inline-flex h-12 w-12 items-center justify-center rounded-full bg-[color-mix(in_oklab,var(--color-foreground)_12%,transparent)] transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_20%,transparent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-[0.97]",
        className,
      )}
      {...props}
    >
      <Layers className="h-5 w-5" />
    </button>
  );
});
