import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { CheckCheck, Inbox, RefreshCw, Search } from "lucide-react";
import type { BulkResultDto, IdentifyCandidateDto, IdentifySuggestionDto, PendingObjectDto } from "@prism/api-client";
import { ActionButton, Button, EmptyState, List, SectionHeader, toast } from "@prism/ui";
import { invalidateMediaHomes, runAction, usePendingItems } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { IdentifyDialog } from "../identify/IdentifyDialog";
import { kindForItem, queryFromFilename } from "../identify/kinds";
import { PendingRow } from "./PendingRow";
import { bulkSummary, CONFIDENT, groupPending, sourceObjectIds, suggestionPicks, type PendingGroup } from "./pendingGroups";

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
  const [identifyingGroup, setIdentifyingGroup] = useState<PendingGroup | null>(null);
  /** The group (or "all") a bulk action is running for. */
  const [bulk, setBulk] = useState<string | null>(null);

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
          person: cand.person ?? null,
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

  /** Runs a bulk action and reports it: a failure names the first file that failed and why. */
  async function runBulk(key: string, rows: PendingObjectDto[], action: () => Promise<BulkResultDto>) {
    setBulk(key);
    await runAction(action, {
      onSuccess: async (result) => {
        const { message, failed } = bulkSummary(result, rows);
        toast(message, failed ? "error" : "info");
        await invalidateMediaHomes(qc, true);
      },
    });
    setBulk(null);
  }

  function acceptAll(key: string, rows: PendingObjectDto[], min: number) {
    const picks = suggestionPicks(rows, min);
    if (picks.length > 0) void runBulk(key, rows, () => prismClient.applyPendingSuggestions(picks));
  }

  async function identifyGroupWith(group: PendingGroup, cand: IdentifyCandidateDto) {
    setIdentifyingGroup(null);
    await runBulk(group.key, group.rows, () =>
      prismClient.identifyPendingGroup({
        source_object_ids: sourceObjectIds(group.rows),
        provider: cand.provider,
        external_id: cand.external_id,
        item_kind: "series",
        title: cand.title,
        year: cand.year,
      }),
    );
  }

  const row = (obj: PendingObjectDto) => (
    <PendingRow
      key={`${obj.source_object_id}:${obj.library_id ?? ""}`}
      obj={obj}
      accepting={accepting === obj.source_object_id || bulk !== null}
      onAccept={() => void accept(obj)}
      onIdentify={() => setIdentifying(obj)}
      onPlay={() => obj.item_id && onPlayItem({ id: obj.item_id, title: obj.guess_title ?? obj.filename })}
    />
  );

  const items = pendingQuery.data;
  const layout = groupPending(items ?? []);
  const confident = suggestionPicks(items ?? [], CONFIDENT).length;
  return (
    <section className="space-y-3" data-testid="pending-tab">
      <SectionHeader
        title="Pending"
        action={
          <div className="flex items-center gap-1">
            {confident > 0 && (
              <ActionButton
                icon={CheckCheck}
                label={`Accept ${confident} confident`}
                variant="secondary"
                disabled={bulk !== null}
                onClick={() => acceptAll("all", items ?? [], CONFIDENT)}
                title={`Accept every suggestion that is at least ${Math.round(CONFIDENT * 100)}% sure`}
                data-testid="pending-accept-confident"
              />
            )}
            <ActionButton
              icon={RefreshCw}
              label="Refresh"
              variant="ghost"
              onClick={() => void pendingQuery.refetch()}
              data-testid="pending-refresh-btn"
            />
          </div>
        }
      />

      {items && items.length === 0 ? (
        <EmptyState icon={Inbox} title="Nothing pending" className="py-8" />
      ) : (
        <div className="space-y-5">
          {layout.groups.map((group) => {
            const suggested = suggestionPicks(group.rows).length;
            const files = sourceObjectIds(group.rows).length;
            return (
              <List
                key={group.key}
                title={`${group.label} · ${files} files`}
                data-testid={`pending-group-${group.label}`}
                action={
                  <div className="flex items-center gap-1">
                    {suggested > 0 && (
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={bulk !== null}
                        onClick={() => acceptAll(group.key, group.rows, 0)}
                        data-testid={`pending-group-accept-${group.label}`}
                      >
                        <CheckCheck className="h-3.5 w-3.5" /> Accept {suggested}
                      </Button>
                    )}
                    {group.show && (
                      <Button
                        size="sm"
                        variant="secondary"
                        disabled={bulk !== null}
                        onClick={() => setIdentifyingGroup(group)}
                        data-testid={`pending-group-identify-${group.label}`}
                      >
                        <Search className="h-3.5 w-3.5" /> Identify show
                      </Button>
                    )}
                  </div>
                }
              >
                {group.rows.map(row)}
              </List>
            );
          })}
          {layout.single.length > 0 && <List title={layout.groups.length > 0 ? "Other files" : undefined}>{layout.single.map(row)}</List>}
        </div>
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

      {identifyingGroup && (
        <IdentifyDialog
          heading="Identify show"
          filename={`${identifyingGroup.label} · ${sourceObjectIds(identifyingGroup.rows).length} episodes`}
          kinds={["tv"]}
          wholeShow
          initialQuery={identifyingGroup.label}
          onSelect={(c) => void identifyGroupWith(identifyingGroup, c)}
          onClose={() => setIdentifyingGroup(null)}
        />
      )}
    </section>
  );
}
