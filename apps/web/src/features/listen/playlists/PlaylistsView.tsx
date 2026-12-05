import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ListMusic, Sparkles } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { ActionButton, Badge, EmptyState, List, ListRow, PageActions } from "@prism/ui";
import { queryKeys, usePlaylists } from "../../../lib/queries";
import { CreatePlaylistDialog } from "./CreatePlaylistDialog";
import { PlaylistDetail } from "./PlaylistDetail";

/**
 * The user's playlists (own and shared); opening one shows its detail in place. `openId` opens a
 * playlist picked elsewhere (the Music shelf); `onOpened` lets the caller forget it.
 */
export function PlaylistsView({ openId, onOpened }: { openId?: string | null; onOpened?: () => void } = {}) {
  const qc = useQueryClient();
  const [selectedId, setSelectedId] = useState<string | null>(openId ?? null);
  useEffect(() => {
    if (!openId) return;
    setSelectedId(openId);
    onOpened?.();
  }, [openId, onOpened]);
  const [creating, setCreating] = useState(false);
  const playlists = usePlaylists().data;

  if (selectedId) return <PlaylistDetail id={selectedId} onBack={() => setSelectedId(null)} />;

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
            void qc.invalidateQueries({ queryKey: queryKeys.playlists() });
            setSelectedId(p.playlist.id);
          }}
        />
      )}
      {playlists?.length === 0 ? (
        <EmptyState icon={ListMusic} title="No playlists yet" />
      ) : (
        <List className="prism-stagger">
          {playlists?.map((p) => (
            <ListRow
              key={p.id}
              icon={p.kind === "smart" ? Sparkles : ListMusic}
              onClick={() => setSelectedId(p.id)}
              data-testid={`playlist-card-${p.name}`}
              title={
                <>
                  <span className="truncate">{p.name}</span>
                  {p.kind === "smart" && <Badge variant="default">smart</Badge>}
                </>
              }
              detail={
                <>
                  {p.item_count} items · {formatDurationMs(p.total_duration_ms)}
                  {!p.is_owner && ` · by ${p.owner_display_name}`}
                  {p.collaborators.length > 0 && ` · ${p.collaborators.length} collaborator${p.collaborators.length === 1 ? "" : "s"}`}
                </>
              }
            />
          ))}
        </List>
      )}
    </div>
  );
}
