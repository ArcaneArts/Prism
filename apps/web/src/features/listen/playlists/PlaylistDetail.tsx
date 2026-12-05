import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowLeft, ArrowUp, ListMusic, Play, Share2, Trash2 } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { ActionButton, Badge, Button, EmptyState, IconButton, List, ListAvatarButton, ListRow, PageActions, Skeleton } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { queryKeys, usePlaylist } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { toQueueItemFromStart } from "../audio";
import { DeletePlaylistDialog } from "./DeletePlaylistDialog";
import { SharePlaylistDialog } from "./SharePlaylistDialog";
import { usePlaylistActions } from "./usePlaylistActions";

/** One playlist: play, reorder and remove entries (when editable), share and delete (owner). */
export function PlaylistDetail({ id, onBack }: { id: string; onBack: () => void }) {
  const { playQueue: play } = useAudioStore();
  const qc = useQueryClient();
  const actions = usePlaylistActions(id);
  const [dialog, setDialog] = useState<"share" | "delete" | null>(null);
  const detail = usePlaylist(id).data;

  if (!detail) return <Skeleton className="h-40 w-full" />;
  const { playlist, entries } = detail;
  const items = entries.map((e) => toQueueItemFromStart(e.item));
  const entryIds = entries.map((e) => e.entry_id).filter((x): x is string => Boolean(x));
  const editable = playlist.can_edit && playlist.kind === "manual";
  // Playing counts as using the playlist: it moves to the front of the Music shelf.
  const playQueue: typeof play = (queue, index) => {
    play(queue, index);
    prismClient
      .markPlaylistPlayed(id)
      .then(() => qc.invalidateQueries({ queryKey: queryKeys.listenHomeAll() }))
      .catch(() => undefined);
  };

  function move(index: number, delta: number) {
    const next = [...entryIds];
    const target = index + delta;
    if (target < 0 || target >= next.length) return;
    [next[index], next[target]] = [next[target]!, next[index]!];
    actions.run(() => prismClient.reorderPlaylist(id, next));
  }

  return (
    <div className="space-y-4" data-testid="playlist-detail" data-playlist-name={playlist.name}>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="ghost" className="-ml-2" onClick={onBack} data-testid="playlist-back-btn">
          <ArrowLeft className="h-4 w-4" /> Playlists
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <h2 className="text-2xl font-semibold tracking-tight">{playlist.name}</h2>
        <Badge variant={playlist.kind === "smart" ? "default" : "secondary"}>{playlist.kind}</Badge>
        <Badge variant="outline">{playlist.visibility}</Badge>
        {!playlist.is_owner && <Badge variant="outline">by {playlist.owner_display_name}</Badge>}
        {playlist.can_edit && !playlist.is_owner && <Badge variant="success">can edit</Badge>}
        <span className="text-xs text-muted-foreground" data-testid="playlist-count">
          {entries.length} items · {formatDurationMs(playlist.total_duration_ms)}
        </span>
        <Button size="sm" className="ml-auto" disabled={items.length === 0} onClick={() => playQueue(items, 0)} data-testid="playlist-play-all">
          <Play className="h-4 w-4 fill-current" /> Play
        </Button>
      </div>

      {entries.length === 0 ? (
        <EmptyState icon={ListMusic} title="Nothing here yet" />
      ) : (
        <List>
          {entries.map((e, idx) => (
            <ListRow
              key={e.entry_id ?? `${e.item.id}-${idx}`}
              data-testid={`playlist-entry-${e.item.title}`}
              data-position={idx}
              leading={
                <ListAvatarButton icon={Play} label={`Play ${e.item.title}`} onClick={() => playQueue(items, idx)} data-testid={`playlist-play-${idx}`} />
              }
              title={<span className="truncate">{e.item.title}</span>}
              detail={e.item.author_or_artist ?? undefined}
              trailing={
                editable && e.entry_id ? (
                  <>
                    <IconButton icon={ArrowUp} label="Move up" size="sm" disabled={idx === 0} onClick={() => move(idx, -1)} data-testid={`playlist-move-up-${idx}`} />
                    <IconButton
                      icon={ArrowDown}
                      label="Move down"
                      size="sm"
                      disabled={idx === entries.length - 1}
                      onClick={() => move(idx, 1)}
                      data-testid={`playlist-move-down-${idx}`}
                    />
                    <IconButton
                      icon={Trash2}
                      label="Remove"
                      size="sm"
                      onClick={() => actions.run(() => prismClient.removePlaylistEntry(id, e.entry_id!))}
                      data-testid={`playlist-remove-${idx}`}
                    />
                  </>
                ) : undefined
              }
            />
          ))}
        </List>
      )}

      {playlist.is_owner && (
        <PageActions>
          <ActionButton icon={Trash2} label="Delete" variant="ghost" onClick={() => setDialog("delete")} data-testid="delete-playlist-btn" />
          <ActionButton icon={Share2} label="Share" variant="outline" onClick={() => setDialog("share")} data-testid="playlist-share-open" />
        </PageActions>
      )}
      {dialog === "share" && <SharePlaylistDialog playlist={playlist} actions={actions} onClose={() => setDialog(null)} />}
      {dialog === "delete" && <DeletePlaylistDialog playlist={playlist} onClose={() => setDialog(null)} onDeleted={onBack} />}
      {actions.error && dialog === null && (
        <p className="text-xs text-red-300" data-testid="playlist-error">
          {actions.error}
        </p>
      )}
    </div>
  );
}
