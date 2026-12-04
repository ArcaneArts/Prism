import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { PlaylistDto } from "@prism/api-client";
import { Button, Dialog } from "@prism/ui";
import { queryKeys, runAction } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";

export function DeletePlaylistDialog({ playlist, onClose, onDeleted }: { playlist: PlaylistDto; onClose: () => void; onDeleted: () => void }) {
  const qc = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Delete ${playlist.name}?`}
      error={error}
      footer={
        <>
          <Button type="button" size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="button"
            size="sm"
            variant="destructive"
            onClick={() =>
              void runAction(() => prismClient.deletePlaylist(playlist.id), {
                setError,
                onSuccess: () => {
                  void qc.invalidateQueries({ queryKey: queryKeys.playlists() });
                  onDeleted();
                },
              })
            }
            data-testid="delete-playlist-confirm"
          >
            Delete
          </Button>
        </>
      }
    >
      <p className="text-sm text-muted-foreground">Collaborators lose access too. The tracks stay in your library.</p>
    </Dialog>
  );
}
