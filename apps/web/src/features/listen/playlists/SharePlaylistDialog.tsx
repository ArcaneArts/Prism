import { useState } from "react";
import { X } from "lucide-react";
import type { PlaylistDto } from "@prism/api-client";
import { Button, Checkbox, Dialog, Field, IconButton, Input, List, ListRow, Select } from "@prism/ui";
import { prismClient } from "../../../lib/store";
import type { PlaylistActions } from "./usePlaylistActions";

/** Visibility and collaborators of a playlist the user owns. */
export function SharePlaylistDialog({ playlist, actions, onClose }: { playlist: PlaylistDto; actions: PlaylistActions; onClose: () => void }) {
  const [username, setUsername] = useState("");
  const [canEdit, setCanEdit] = useState(true);
  const id = playlist.id;
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Share ${playlist.name}`}
      onSubmit={() => {
        if (!username.trim()) return;
        actions.run(() => prismClient.setPlaylistCollaborator(id, username.trim(), canEdit));
        setUsername("");
      }}
      error={actions.error}
      errorTestId="playlist-error"
      footer={
        <Button type="button" size="sm" onClick={onClose}>
          Done
        </Button>
      }
    >
      <Field label="Who can find it">
        <Select
          value={playlist.visibility}
          onChange={(e) => actions.run(() => prismClient.updatePlaylist(id, { visibility: e.target.value as "private" | "shared" | "public" }))}
          data-testid="playlist-visibility"
        >
          <option value="private">Only people I add</option>
          <option value="shared">Shared</option>
          <option value="public">Everyone on this worker</option>
        </Select>
      </Field>
      <Field label="Add a person">
        <div className="flex items-center gap-2">
          <Input placeholder="Username" value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="off" data-testid="share-username" />
          <Checkbox className="shrink-0 text-xs" label="Can edit" checked={canEdit} onChange={(e) => setCanEdit(e.target.checked)} data-testid="share-can-edit" />
          <Button type="submit" size="sm" variant="outline" className="h-9 shrink-0" disabled={!username.trim()} data-testid="share-btn">
            Add
          </Button>
        </div>
      </Field>
      {playlist.collaborators.length > 0 && (
        <List>
          {playlist.collaborators.map((c) => (
            <ListRow
              key={c.user_id}
              className="min-h-11"
              data-testid={`playlist-collaborator-${c.username}`}
              title={c.display_name}
              detail={`@${c.username}`}
              trailing={
                <>
                  <span className="text-xs text-muted-foreground">{c.can_edit ? "Can edit" : "View only"}</span>
                  <IconButton
                    type="button"
                    icon={X}
                    label={`Remove ${c.display_name}`}
                    size="sm"
                    onClick={() =>
                      actions.run(async () => {
                        await prismClient.removePlaylistCollaborator(id, c.user_id);
                        return prismClient.getPlaylist(id);
                      })
                    }
                  />
                </>
              }
            />
          ))}
        </List>
      )}
    </Dialog>
  );
}
