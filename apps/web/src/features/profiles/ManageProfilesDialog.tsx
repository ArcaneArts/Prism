import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Baby, Lock, Plus, Trash2, UserRound } from "lucide-react";
import type { ProfileDto } from "@prism/api-client";
import { Button, Dialog, IconButton, List, ListRow, errorText } from "@prism/ui";
import { queryKeys } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { NewProfileDialog } from "./NewProfileDialog";

const limits = (p: ProfileDto) =>
  [p.max_content_rating && `Up to ${p.max_content_rating}`, p.max_bitrate_bps && `${Math.round(p.max_bitrate_bps / 1000)} kbps`]
    .filter(Boolean)
    .join(" · ");

/**
 * Sub-profiles of the signed-in account, or with `userId`, of that user's (an admin managing
 * them). "Add profile" swaps in the new-profile form.
 */
export function ManageProfilesDialog({ profiles, onClose, userId }: { profiles: ProfileDto[]; onClose: () => void; userId?: string }) {
  const qc = useQueryClient();
  const [adding, setAdding] = useState(false);
  const [deleting, setDeleting] = useState<ProfileDto | null>(null);
  const refresh = () =>
    qc.invalidateQueries({ queryKey: userId ? queryKeys.admin.userPart(userId, "profiles") : queryKeys.profiles() });

  const remove = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (id: string) => userId ? prismClient.deleteUserProfile(userId, id) : prismClient.deleteProfile(id),
    onSuccess: async () => {
      await refresh();
      setDeleting(null);
    },
  });

  if (adding) return <NewProfileDialog userId={userId} onCreated={refresh} onBack={() => setAdding(false)} />;

  if (deleting) {
    const cancel = () => {
      if (remove.isPending) return;
      remove.reset();
      setDeleting(null);
    };
    return (
      <Dialog
        key="delete"
        open
        onClose={cancel}
        title="Delete profile?"
        error={remove.error && errorText(remove.error)}
        errorTestId="delete-profile-error"
        footer={
          <>
            <Button type="button" size="sm" variant="ghost" data-autofocus disabled={remove.isPending} onClick={cancel}>
              Cancel
            </Button>
            <Button
              type="button"
              size="sm"
              variant="destructive"
              disabled={remove.isPending}
              onClick={() => remove.mutate(deleting.id)}
              data-testid="delete-profile-confirm"
            >
              {remove.isPending ? "Deleting…" : remove.error ? "Retry deletion" : "Delete profile"}
            </Button>
          </>
        }
      >
        <p className="text-sm [overflow-wrap:anywhere]">
          Deleting <strong><bdi>{deleting.name}</bdi></strong> permanently removes this profile’s bookshelves, notes, highlights,
          bookmarks and progress. Devices using this profile will sign out. Your library files stay in place.
        </p>
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title="Profiles"
      closeTestId="close-profiles-dialog"
      data-testid="profiles-dialog"
      footer={
        <Button size="sm" onClick={() => setAdding(true)} data-testid="add-profile-open">
          <Plus className="h-4 w-4" /> Add profile
        </Button>
      }
    >
      {profiles.length === 0 ? (
        <p className="text-sm text-muted-foreground">No profiles yet.</p>
      ) : (
        <List>
          {profiles.map((p) => (
            <ListRow
              key={p.id}
              icon={p.is_kids ? Baby : UserRound}
              title={
                <>
                  {p.name}
                  {p.has_pin && <Lock className="h-3 w-3 text-muted-foreground" />}
                </>
              }
              detail={limits(p)}
              data-testid={`profile-row-${p.name}`}
              trailing={
                <IconButton icon={Trash2} label={`Delete ${p.name}`} size="sm" onClick={() => setDeleting(p)} data-testid={`delete-profile-${p.name}`} />
              }
            />
          ))}
        </List>
      )}
    </Dialog>
  );
}
