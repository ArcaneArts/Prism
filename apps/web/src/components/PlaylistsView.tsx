import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, ListMusic, Play, Share2, Sparkles, Trash2, X } from "lucide-react";
import type {
  MediaItemSummaryDto,
  PlaylistDetailResponse,
  SmartRuleGroup,
  SmartSort,
} from "@prism/api-client";
import { formatDurationMs, type AudioQueueItem } from "@prism/player";
import { Badge, Button, Card, Dialog, Field, Input, Select } from "@prism/ui";
import { ActionButton, PageActions } from "./PageActions";
import { useAudioStore } from "../lib/audioStore";
import { prismClient } from "../lib/store";
import { SORTS, SmartRuleBuilder } from "./SmartRuleBuilder";

export function toQueueItem(item: MediaItemSummaryDto): AudioQueueItem {
  return {
    id: item.id,
    title: item.title,
    subtitle: item.subtitle,
    authorOrArtist: item.author_or_artist,
    itemKind: item.item_kind,
    posterArtifactId: item.poster_artifact_id,
    durationMs: item.duration_ms,
    startPositionMs: 0,
  };
}

const EMPTY_RULES: SmartRuleGroup = { match_mode: "all", rules: [{ field: "genre", operator: "is", value: "" }], groups: [] };

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : "Request failed";
}

export function PlaylistsView() {
  const qc = useQueryClient();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const playlistsQuery = useQuery({ queryKey: ["playlists"], queryFn: () => prismClient.listPlaylists() });

  if (selectedId) {
    return <PlaylistDetail id={selectedId} onBack={() => setSelectedId(null)} />;
  }

  return (
    <div className="space-y-4" data-testid="playlists-view">
      <PageActions>
        <ActionButton icon={ListMusic} label="New playlist" onClick={() => setCreating(true)} data-testid="new-playlist-btn" />
      </PageActions>
      {creating && (
        <CreatePlaylistDialog
          onClose={() => setCreating(false)}
          onCreated={(p) => {
            setCreating(false);
            void qc.invalidateQueries({ queryKey: ["playlists"] });
            setSelectedId(p.playlist.id);
          }}
        />
      )}
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
        {playlistsQuery.data?.map((p) => (
          <Card
            key={p.id}
            className="p-4 cursor-pointer hover:bg-zinc-900/70 space-y-1"
            onClick={() => setSelectedId(p.id)}
            data-testid={`playlist-card-${p.name}`}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="font-medium truncate">{p.name}</span>
              <Badge variant={p.kind === "smart" ? "default" : "secondary"}>
                {p.kind === "smart" ? <Sparkles className="h-3 w-3 mr-1" /> : null}
                {p.kind}
              </Badge>
            </div>
            <div className="text-xs text-muted-foreground">
              {p.item_count} items · {formatDurationMs(p.total_duration_ms)}
              {!p.is_owner && ` · by ${p.owner_display_name}`}
              {p.collaborators.length > 0 && ` · ${p.collaborators.length} collaborator(s)`}
            </div>
          </Card>
        ))}
        {playlistsQuery.data?.length === 0 && (
          <p className="text-sm text-muted-foreground">No playlists yet.</p>
        )}
      </div>
    </div>
  );
}

function CreatePlaylistDialog({ onCreated, onClose }: { onCreated: (p: PlaylistDetailResponse) => void; onClose: () => void }) {
  const [name, setName] = useState("");
  const [kind, setKind] = useState<"manual" | "smart">("manual");
  const [rules, setRules] = useState<SmartRuleGroup>(EMPTY_RULES);
  const [sort, setSort] = useState<SmartSort>("title_asc");
  const [limit, setLimit] = useState("");
  const [preview, setPreview] = useState<MediaItemSummaryDto[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const limitNum = limit.trim() ? Number(limit) : null;

  async function runPreview() {
    setError(null);
    try {
      setPreview(await prismClient.previewSmartPlaylist({ rules, sort, limit: limitNum }));
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function create() {
    setError(null);
    try {
      onCreated(
        await prismClient.createPlaylist({
          name,
          kind,
          description: null,
          visibility: "private",
          smart_rules: kind === "smart" ? rules : null,
          smart_sort: kind === "smart" ? sort : null,
          smart_limit: kind === "smart" ? limitNum : null,
          item_ids: [],
        })
      );
    } catch (err) {
      setError(errorText(err));
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title="New playlist"
      className={kind === "smart" ? "sm:max-w-2xl" : undefined}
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
          <Button type="submit" size="sm" disabled={!name.trim()} data-testid="create-playlist-btn">
            Create
          </Button>
        </>
      }
      data-testid="create-playlist-form"
    >
      <div className="flex flex-wrap gap-2">
        <Input
          className="min-w-0 flex-1"
          placeholder="Name"
          value={name}
          onChange={(e) => setName(e.target.value)}
          data-testid="new-playlist-name"
        />
        <Select
          className="w-auto"
          value={kind}
          onChange={(e) => setKind(e.target.value as "manual" | "smart")}
          data-testid="new-playlist-kind"
        >
          <option value="manual">Manual</option>
          <option value="smart">Smart (rules)</option>
        </Select>
      </div>
      {kind === "smart" && (
        <div className="space-y-3">
          <SmartRuleBuilder value={rules} onChange={setRules} />
          <div className="flex flex-wrap items-center gap-2 text-sm">
            Sort
            <select
              className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
              value={sort}
              onChange={(e) => setSort(e.target.value as SmartSort)}
              data-testid="smart-sort"
            >
              {SORTS.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.label}
                </option>
              ))}
            </select>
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
            <ul className="text-xs space-y-1" data-testid="smart-preview-list">
              <li className="text-muted-foreground">{preview.length} matching items</li>
              {preview.slice(0, 50).map((it) => (
                <li key={it.id} data-testid={`smart-preview-item-${it.title}`}>
                  {it.title} {it.author_or_artist ? `— ${it.author_or_artist}` : ""}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </Dialog>
  );
}

function PlaylistDetail({ id, onBack }: { id: string; onBack: () => void }) {
  const qc = useQueryClient();
  const { playQueue } = useAudioStore();
  const [shareUser, setShareUser] = useState("");
  const [shareEdit, setShareEdit] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"share" | "delete" | null>(null);
  const detailQuery = useQuery({ queryKey: ["playlist", id], queryFn: () => prismClient.getPlaylist(id) });

  const apply = useMutation({
    mutationFn: (fn: () => Promise<PlaylistDetailResponse | void>) => fn(),
    onSuccess: (data) => {
      setError(null);
      if (data) qc.setQueryData(["playlist", id], data);
      void qc.invalidateQueries({ queryKey: ["playlists"] });
    },
    onError: (err) => setError(errorText(err)),
  });

  const detail = detailQuery.data;
  if (!detail) {
    return <p className="text-sm text-muted-foreground">Loading playlist…</p>;
  }
  const { playlist, entries } = detail;
  const items = entries.map((e) => toQueueItem(e.item));
  const entryIds = entries.map((e) => e.entry_id).filter((x): x is string => Boolean(x));

  function move(index: number, delta: number) {
    const next = [...entryIds];
    const target = index + delta;
    if (target < 0 || target >= next.length) return;
    [next[index], next[target]] = [next[target]!, next[index]!];
    apply.mutate(() => prismClient.reorderPlaylist(id, next));
  }

  return (
    <div className="space-y-4" data-testid="playlist-detail" data-playlist-name={playlist.name}>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="ghost" onClick={onBack} data-testid="playlist-back-btn">
          ← Playlists
        </Button>
        <h2 className="text-lg font-semibold">{playlist.name}</h2>
        <Badge variant={playlist.kind === "smart" ? "default" : "secondary"}>{playlist.kind}</Badge>
        <Badge variant="outline">{playlist.visibility}</Badge>
        {!playlist.is_owner && <Badge variant="outline">by {playlist.owner_display_name}</Badge>}
        {playlist.can_edit && !playlist.is_owner && <Badge variant="success">can edit</Badge>}
        <span className="text-xs text-muted-foreground" data-testid="playlist-count">
          {entries.length} items · {formatDurationMs(playlist.total_duration_ms)}
        </span>
        <Button
          size="sm"
          className="ml-auto"
          disabled={items.length === 0}
          onClick={() => playQueue(items, 0)}
          data-testid="playlist-play-all"
        >
          <Play className="h-4 w-4 fill-current" /> Play
        </Button>
      </div>

      <Card className="divide-y divide-border overflow-hidden">
        {entries.map((e, idx) => (
          <div
            key={e.entry_id ?? `${e.item.id}-${idx}`}
            className="flex items-center justify-between gap-3 px-4 py-2"
            data-testid={`playlist-entry-${e.item.title}`}
            data-position={idx}
          >
            <div className="flex items-center gap-3 min-w-0">
              <Button size="icon" variant="ghost" className="h-8 w-8" onClick={() => playQueue(items, idx)} data-testid={`playlist-play-${idx}`}>
                <Play className="h-4 w-4 fill-current" />
              </Button>
              <div className="min-w-0">
                <div className="text-sm font-medium truncate">{e.item.title}</div>
                <div className="text-xs text-muted-foreground truncate">{e.item.author_or_artist ?? ""}</div>
              </div>
            </div>
            {playlist.can_edit && playlist.kind === "manual" && e.entry_id && (
              <div className="flex items-center gap-1">
                <Button size="icon" variant="ghost" className="h-8 w-8" disabled={idx === 0} onClick={() => move(idx, -1)} data-testid={`playlist-move-up-${idx}`}>
                  <ArrowUp className="h-4 w-4" />
                </Button>
                <Button size="icon" variant="ghost" className="h-8 w-8" disabled={idx === entries.length - 1} onClick={() => move(idx, 1)} data-testid={`playlist-move-down-${idx}`}>
                  <ArrowDown className="h-4 w-4" />
                </Button>
                <Button
                  size="icon"
                  variant="ghost"
                  className="h-8 w-8"
                  onClick={() => apply.mutate(() => prismClient.removePlaylistEntry(id, e.entry_id!))}
                  data-testid={`playlist-remove-${idx}`}
                >
                  <Trash2 className="h-4 w-4" />
                </Button>
              </div>
            )}
          </div>
        ))}
        {entries.length === 0 && <p className="p-4 text-sm text-muted-foreground">Nothing here yet.</p>}
      </Card>

      {playlist.is_owner && (
        <PageActions>
          <ActionButton icon={Trash2} label="Delete" variant="ghost" onClick={() => setDialog("delete")} data-testid="delete-playlist-btn" />
          <ActionButton icon={Share2} label="Share" variant="outline" onClick={() => setDialog("share")} data-testid="playlist-share-open" />
        </PageActions>
      )}
      <Dialog
        open={dialog === "share"}
        onClose={() => setDialog(null)}
        title={`Share ${playlist.name}`}
        onSubmit={() => {
          if (!shareUser.trim()) return;
          apply.mutate(() => prismClient.setPlaylistCollaborator(id, shareUser.trim(), shareEdit));
          setShareUser("");
        }}
        error={error}
        errorTestId="playlist-error"
        footer={
          <Button type="button" size="sm" onClick={() => setDialog(null)}>
            Done
          </Button>
        }
      >
        <Field label="Who can find it">
          <Select
            value={playlist.visibility}
            onChange={(e) =>
              apply.mutate(() => prismClient.updatePlaylist(id, { visibility: e.target.value as "private" | "shared" | "public" }))
            }
            data-testid="playlist-visibility"
          >
            <option value="private">Only people I add</option>
            <option value="shared">Shared</option>
            <option value="public">Everyone on this worker</option>
          </Select>
        </Field>
        <Field label="Add a person">
          <div className="flex items-center gap-2">
            <Input placeholder="Username" value={shareUser} onChange={(e) => setShareUser(e.target.value)} autoComplete="off" data-testid="share-username" />
            <label className="flex shrink-0 items-center gap-1.5 text-xs">
              <input type="checkbox" checked={shareEdit} onChange={(e) => setShareEdit(e.target.checked)} data-testid="share-can-edit" />
              Can edit
            </label>
            <Button type="submit" size="sm" variant="outline" className="h-9 shrink-0" disabled={!shareUser.trim()} data-testid="share-btn">
              Add
            </Button>
          </div>
        </Field>
        {playlist.collaborators.length > 0 && (
          <ul className="divide-y divide-border rounded-md border border-border text-sm">
            {playlist.collaborators.map((c) => (
              <li key={c.user_id} className="flex items-center gap-2 px-3 py-2" data-testid={`playlist-collaborator-${c.username}`}>
                <span className="min-w-0 flex-1 truncate">
                  {c.display_name} <span className="text-xs text-muted-foreground">@{c.username}</span>
                </span>
                <span className="text-xs text-muted-foreground">{c.can_edit ? "Can edit" : "View only"}</span>
                <Button
                  type="button"
                  size="icon"
                  variant="ghost"
                  className="h-7 w-7"
                  title="Remove"
                  onClick={() =>
                    apply.mutate(async () => {
                      await prismClient.removePlaylistCollaborator(id, c.user_id);
                      return prismClient.getPlaylist(id);
                    })
                  }
                >
                  <X className="h-3.5 w-3.5" />
                </Button>
              </li>
            ))}
          </ul>
        )}
      </Dialog>
      <Dialog
        open={dialog === "delete"}
        onClose={() => setDialog(null)}
        title={`Delete ${playlist.name}?`}
        footer={
          <>
            <Button type="button" size="sm" variant="ghost" onClick={() => setDialog(null)}>
              Cancel
            </Button>
            <Button
              type="button"
              size="sm"
              variant="destructive"
              onClick={async () => {
                try {
                  await prismClient.deletePlaylist(id);
                  void qc.invalidateQueries({ queryKey: ["playlists"] });
                  onBack();
                } catch (err) {
                  setError(errorText(err));
                }
              }}
              data-testid="delete-playlist-confirm"
            >
              Delete
            </Button>
          </>
        }
      >
        <p className="text-sm text-muted-foreground">Collaborators lose access too. The tracks stay in your library.</p>
      </Dialog>
      {error && dialog === null && (
        <p className="text-xs text-red-300" data-testid="playlist-error">
          {error}
        </p>
      )}
    </div>
  );
}

/** "Add to playlist" menu for a track row: lists manual playlists the user can edit. */
export function AddToPlaylistButton({ item }: { item: MediaItemSummaryDto }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const playlistsQuery = useQuery({
    queryKey: ["playlists"],
    queryFn: () => prismClient.listPlaylists(),
    enabled: open,
  });
  const editable = (playlistsQuery.data ?? []).filter((p) => p.can_edit && p.kind === "manual");
  return (
    <div className="relative">
      <Button
        size="icon"
        variant="ghost"
        className="h-8 w-8"
        title="Add to playlist"
        onClick={() => setOpen((o) => !o)}
        data-testid={`add-to-playlist-${item.title}`}
      >
        <ListMusic className="h-4 w-4" />
      </Button>
      {open && (
        <div className="absolute right-0 z-30 mt-1 w-56 rounded-md border border-zinc-700 bg-zinc-950 p-1 shadow-lg">
          {editable.length === 0 && <p className="p-2 text-xs text-muted-foreground">No editable playlists</p>}
          {editable.map((p) => (
            <button
              key={p.id}
              className="block w-full rounded px-2 py-1.5 text-left text-sm hover:bg-zinc-800"
              onClick={async () => {
                await prismClient.addPlaylistItems(p.id, [item.id]);
                void qc.invalidateQueries({ queryKey: ["playlists"] });
                void qc.invalidateQueries({ queryKey: ["playlist", p.id] });
                setDone(p.name);
                setOpen(false);
              }}
              data-testid={`add-to-playlist-option-${p.name}`}
            >
              {p.name}
            </button>
          ))}
        </div>
      )}
      {done && (
        <span className="sr-only" data-testid={`added-to-playlist-${item.title}`}>
          Added to {done}
        </span>
      )}
    </div>
  );
}
