import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Inbox, RefreshCw } from "lucide-react";
import type { IdentifyCandidateDto, IdentifySuggestionDto, PendingObjectDto } from "@prism/api-client";
import { ActionButton, EmptyState, List, SectionHeader } from "@prism/ui";
import { invalidateMediaHomes, runAction, usePendingItems } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { IdentifyDialog } from "../identify/IdentifyDialog";
import { kindForItem, queryFromFilename } from "../identify/kinds";
import { PendingRow } from "./PendingRow";

/** The title ingest parsed; a file it couldn't parse is titled by its name, so clean that up. */
function searchFor(obj: PendingObjectDto): string {
  const guess = obj.guess_title?.trim();
  return guess && guess !== obj.filename ? guess : queryFromFilename(obj.filename);
}

export function PendingSection({ onPlayItem }: { onPlayItem: (item: { id: string; title: string }) => void }) {
  const qc = useQueryClient();
  const pendingQuery = usePendingItems();
  const [identifying, setIdentifying] = useState<PendingObjectDto | null>(null);
  const [accepting, setAccepting] = useState<string | null>(null);

  const done = async () => {
    setIdentifying(null);
    await invalidateMediaHomes(qc, true);
  };

  async function identifyWith(cand: IdentifyCandidateDto) {
    if (!identifying?.item_id) return;
    const itemId = identifying.item_id;
    await runAction(
      () =>
        prismClient.identifyItem(itemId, {
          provider: cand.provider,
          external_id: cand.external_id,
          item_kind: cand.item_kind,
          title: cand.title,
          year: cand.year,
          season_number: cand.season_number,
          episode_number: cand.episode_number,
        }),
      { onSuccess: done }
    );
  }

  /** Throws so the dialog can show what went wrong next to the suggestion. */
  async function applySuggestion(obj: PendingObjectDto, s: IdentifySuggestionDto) {
    await prismClient.applyIdentifySuggestion(obj.source_object_id, s.id);
    await done();
  }

  async function accept(obj: PendingObjectDto) {
    const top = obj.top_suggestion;
    if (!top) return;
    setAccepting(obj.source_object_id);
    await runAction(() => prismClient.applyIdentifySuggestion(obj.source_object_id, top.id), {
      successMessage: `Identified as ${top.title}`,
      onSuccess: async () => {
        await invalidateMediaHomes(qc, true);
      },
    });
    setAccepting(null);
  }

  const items = pendingQuery.data;
  return (
    <section className="space-y-3" data-testid="pending-tab">
      <SectionHeader
        title="Pending"
        action={
          <ActionButton
            icon={RefreshCw}
            label="Refresh"
            variant="ghost"
            onClick={() => void pendingQuery.refetch()}
            data-testid="pending-refresh-btn"
          />
        }
      />

      {items && items.length === 0 ? (
        <EmptyState icon={Inbox} title="Nothing pending" className="py-8" />
      ) : (
        <List>
          {items?.map((obj) => (
            <PendingRow
              key={`${obj.source_object_id}:${obj.library_id ?? ""}`}
              obj={obj}
              accepting={accepting === obj.source_object_id}
              onAccept={() => void accept(obj)}
              onIdentify={() => setIdentifying(obj)}
              onPlay={() => obj.item_id && onPlayItem({ id: obj.item_id, title: obj.guess_title ?? obj.filename })}
            />
          ))}
        </List>
      )}

      {identifying && (
        <IdentifyDialog
          filename={identifying.filename}
          initialKind={kindForItem(identifying.item_kind, identifying.filename)}
          initialQuery={searchFor(identifying)}
          initialPerson={identifying.guess_artist ?? ""}
          sourceObjectId={identifying.source_object_id}
          onApplySuggestion={(s) => applySuggestion(identifying, s)}
          onSelect={identifyWith}
          onClose={() => setIdentifying(null)}
        />
      )}
    </section>
  );
}
