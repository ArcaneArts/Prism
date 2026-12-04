import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ListMusic } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { IconButton, Menu, MenuItem, toast } from "@prism/ui";
import { queryKeys, runAction, usePlaylists } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";

/** "Add to playlist" menu for a track row: lists manual playlists the user can edit. */
export function AddToPlaylistButton({ item }: { item: MediaItemSummaryDto }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const playlistsQuery = usePlaylists(open);
  const editable = (playlistsQuery.data ?? []).filter((p) => p.can_edit && p.kind === "manual");
  return (
    <>
      <Menu
        align="end"
        onOpenChange={setOpen}
        trigger={(props) => <IconButton {...props} icon={ListMusic} label="Add to playlist" size="sm" data-testid={`add-to-playlist-${item.title}`} />}
      >
        {editable.length === 0 && <p className="px-3 py-2 text-xs text-muted-foreground">No playlists you can edit</p>}
        {editable.map((p) => (
          <MenuItem
            key={p.id}
            icon={ListMusic}
            onSelect={async () => {
              await runAction(() => prismClient.addPlaylistItems(p.id, [item.id]), {
                onSuccess: () => {
                  void qc.invalidateQueries({ queryKey: queryKeys.playlists() });
                  void qc.invalidateQueries({ queryKey: queryKeys.playlist(p.id) });
                  setDone(p.name);
                  toast(`Added to ${p.name}`);
                },
              });
            }}
            data-testid={`add-to-playlist-option-${p.name}`}
          >
            {p.name}
          </MenuItem>
        ))}
      </Menu>
      {done && (
        <span className="sr-only" data-testid={`added-to-playlist-${item.title}`}>
          Added to {done}
        </span>
      )}
    </>
  );
}
