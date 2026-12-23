import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { MediaItemSummaryDto, PlaylistDetailResponse, SmartRuleGroup, SmartSort } from "@prism/api-client";
import { Button, Dialog, Input, List, ListRow, Select, errorText } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { SORTS, SmartRuleBuilder } from "./SmartRuleBuilder";

const EMPTY_RULES: SmartRuleGroup = { match_mode: "all", rules: [{ field: "genre", operator: "is", value: "" }], groups: [] };

/** New manual or smart playlist. Smart playlists get the rule editor, sort, limit and a preview. */
export function CreatePlaylistDialog({ onCreated, onClose }: { onCreated: (p: PlaylistDetailResponse) => void; onClose: () => void }) {
  const [name, setName] = useState("");
  const [kind, setKind] = useState<"manual" | "smart">("manual");
  const [rules, setRules] = useState<SmartRuleGroup>(EMPTY_RULES);
  const [sort, setSort] = useState<SmartSort>("title_asc");
  const [limit, setLimit] = useState("");
  const [preview, setPreview] = useState<MediaItemSummaryDto[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const queries = useQueryClient();
  const limitNum = limit.trim() ? Number(limit) : null;
  const smart = kind === "smart";

  async function runPreview() {
    setError(null);
    try {
      setPreview(await prismClient.previewSmartPlaylist({ rules, sort, limit: limitNum }));
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function create() {
    if (saving) return;
    setSaving(true);
    setError(null);
    try {
      onCreated(
        await prismClient.createPlaylist({
          name,
          kind,
          description: null,
          visibility: "private",
          smart_rules: smart ? rules : null,
          smart_sort: smart ? sort : null,
          smart_limit: smart ? limitNum : null,
          item_ids: [],
        }),
      );
    } catch (err) {
      if (err instanceof TypeError || err instanceof SyntaxError) {
        void queries.invalidateQueries({ queryKey: queryKeys.playlists() });
        setError("Couldn't confirm creation. Check your playlists before trying again.");
      } else {
        setError(errorText(err));
      }
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title="New playlist"
      dismissible={false}
      className={smart ? "sm:max-w-2xl" : undefined}
      onSubmit={() => {
        if (name.trim()) void create();
      }}
      error={error}
      errorTestId="create-playlist-error"
      footer={
        <>
          <Button type="button" size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={saving || !name.trim()} data-testid="create-playlist-btn">
            Create
          </Button>
        </>
      }
      data-testid="create-playlist-form"
    >
      <div className="flex flex-wrap gap-2">
        <Input className="min-w-0 flex-1" placeholder="Name" value={name} onChange={(e) => setName(e.target.value)} data-testid="new-playlist-name" />
        <Select className="w-auto" value={kind} onChange={(e) => setKind(e.target.value as "manual" | "smart")} data-testid="new-playlist-kind" aria-label="Kind">
          <option value="manual">Manual</option>
          <option value="smart">Smart (rules)</option>
        </Select>
      </div>
      {smart && (
        <div className="space-y-3">
          <SmartRuleBuilder value={rules} onChange={setRules} />
          <div className="flex flex-wrap items-center gap-2 text-sm">
            Sort
            <Select compact className="w-auto" value={sort} onChange={(e) => setSort(e.target.value as SmartSort)} data-testid="smart-sort">
              {SORTS.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.label}
                </option>
              ))}
            </Select>
            Limit
            <Input
              type="number"
              min={1}
              className="h-8 w-24"
              placeholder="none"
              value={limit}
              onChange={(e) => setLimit(e.target.value)}
              data-testid="smart-limit"
            />
            <Button type="button" size="sm" variant="outline" onClick={runPreview} data-testid="smart-preview-btn">
              Preview
            </Button>
          </div>
          {preview && (
            <List title={`${preview.length} matching`} data-testid="smart-preview-list">
              {preview.slice(0, 50).map((it) => (
                <ListRow
                  key={it.id}
                  className="min-h-10 py-1.5"
                  data-testid={`smart-preview-item-${it.title}`}
                  title={<span className="truncate font-normal">{it.title}</span>}
                  trailing={it.author_or_artist ? <span className="text-xs text-muted-foreground">{it.author_or_artist}</span> : undefined}
                />
              ))}
            </List>
          )}
        </div>
      )}
    </Dialog>
  );
}
