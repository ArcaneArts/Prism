import { forwardRef, useState, type ComponentPropsWithoutRef, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { MoreHorizontal, Pencil, SearchCheck } from "lucide-react";
import type { IdentifyCandidateDto, MediaItemDetailDto, MediaItemSummaryDto } from "@prism/api-client";
import { IconButton, Menu, MenuItem, MenuSeparator, cn, toast } from "@prism/ui";
import { useDetailStore } from "../../../lib/detailStore";
import { invalidateMediaHomes, runAction, useItemDetail, useRestrictions } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { IdentifyDialog } from "../../import/identify/IdentifyDialog";
import type { IdentifySearchKind } from "../../import/identify/kinds";
import { MetadataEditor } from "./MetadataEditor";

/** Editing belongs to the main profile; the worker still checks write access to the library. */
export function useCanEdit(): boolean {
  const r = useRestrictions();
  return r.isSuccess && !r.data.profile_id;
}

/** The Fix match search for a kind of title. */
const FIX_KIND: Record<string, IdentifySearchKind> = {
  movie: "movie",
  series: "tv",
  album: "album",
  audiobook: "audiobook",
  ebook: "ebook",
  podcast_episode: "podcast",
  track: "track",
};

export interface TitleMenuProps {
  /** The title the page shows. */
  item: MediaItemSummaryDto;
  detail?: MediaItemDetailDto;
  /** A podcast page fixes its show through one of its episodes, and has no editor of its own. */
  podcastEpisode?: MediaItemSummaryDto;
  /** The search's first words; the title by default. */
  query?: string;
  variant?: "hero" | "card";
  /** Optional actions supplied by the owning card, such as shelf actions. */
  children?: ReactNode;
}

/**
 * "More" on a title: Edit details (the metadata editor) and Fix match (search a catalog again and
 * re-file the title). A fixed show re-files all its episodes; a fixed podcast renames its show.
 */
export function TitleMenu({ item, detail, podcastEpisode, query, variant = "hero", children }: TitleMenuProps) {
  const qc = useQueryClient();
  const canEdit = useCanEdit();
  const [editing, setEditing] = useState(false);
  const [fixing, setFixing] = useState(false);
  const target = podcastEpisode ?? item;
  const fixKind = FIX_KIND[target.item_kind];
  // A card has no detail of its own: fetch it when the editor opens.
  const fetched = useItemDetail(canEdit && editing && !detail ? item.id : null).data;
  const editable = detail ?? fetched;
  if (!canEdit && !children) return null;

  async function fix(cand: IdentifyCandidateDto) {
    await runAction(
      () =>
        prismClient.identifyItem(target.id, {
          provider: cand.provider,
          external_id: cand.external_id,
          item_kind: cand.item_kind,
          title: cand.title,
          year: cand.year,
          season_number: cand.season_number,
          episode_number: cand.episode_number,
          person: cand.person ?? null,
        }),
      {
        onSuccess: async (res: { item_id: string }) => {
          setFixing(false);
          // A show re-filed under another show has a new page; a podcast's page follows its episode.
          // Move first, so the old page (whose show may be gone) isn't refetched below.
          if (res.item_id !== item.id || podcastEpisode) {
            flushSync(() => useDetailStore.getState().replaceTop({ kind: "item", id: res.item_id }));
          }
          await Promise.all([qc.invalidateQueries(), invalidateMediaHomes(qc, true)]);
          toast(`Matched to ${cand.title}`, "info");
        },
      },
    );
  }

  const person =
    target.item_kind === "album" || target.item_kind === "audiobook" || target.item_kind === "ebook"
      ? (target.author_or_artist ?? "")
      : "";
  return (
    <>
      <Menu
        align={variant === "hero" ? "start" : "end"}
        width={200}
        className={variant === "card" ? "max-sm:[&_[role=menuitem]]:min-h-11" : undefined}
        trigger={(props) =>
          variant === "hero" ? (
            <HeroMore {...props} />
          ) : (
            <IconButton
              {...props}
              icon={MoreHorizontal}
              label={`More for ${item.title}`}
              variant="secondary"
              className="-mr-1 -mt-1 rounded-full max-sm:h-11 max-sm:w-11 max-sm:border-4 max-sm:border-transparent max-sm:bg-clip-padding"
              data-testid={`title-menu-${item.title}`}
            />
          )
        }
        data-testid="title-menu-list"
      >
        {children}
        {canEdit && children && <MenuSeparator />}
        {canEdit && !podcastEpisode && (
          <MenuItem icon={Pencil} disabled={variant === "hero" && !detail} onSelect={() => setEditing(true)} data-testid="title-menu-edit">
            Edit details
          </MenuItem>
        )}
        {canEdit && fixKind && (
          <MenuItem icon={SearchCheck} onSelect={() => setFixing(true)} data-testid="title-menu-fix">
            Fix match
          </MenuItem>
        )}
      </Menu>
      {canEdit && editing && editable && <MetadataEditor detail={editable} onClose={() => setEditing(false)} />}
      {canEdit && fixing && fixKind && (
        <IdentifyDialog
          heading="Fix match"
          filename={query ?? item.title}
          kinds={[fixKind]}
          wholeShow={target.item_kind === "series"}
          initialQuery={query ?? item.title}
          initialPerson={person}
          onSelect={(c) => void fix(c)}
          onClose={() => setFixing(false)}
        />
      )}
    </>
  );
}

const HeroMore = forwardRef<HTMLButtonElement, ComponentPropsWithoutRef<"button">>(function HeroMore({ className, ...props }, ref) {
  return (
    <button
      ref={ref}
      type="button"
      aria-label="More"
      title="More"
      data-testid="title-menu"
      className={cn(
        "inline-flex h-12 w-12 items-center justify-center rounded-full bg-[color-mix(in_oklab,var(--color-foreground)_12%,transparent)] transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_20%,transparent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-[0.97]",
        className,
      )}
      {...props}
    >
      <MoreHorizontal className="h-5 w-5" />
    </button>
  );
});
