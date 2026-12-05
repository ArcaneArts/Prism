import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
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
  const [error, setError] = useState<string | null>(null);
  const refresh = () =>
    qc.invalidateQueries({ queryKey: userId ? queryKeys.admin.userPart(userId, "profiles") : queryKeys.profiles() });

  if (adding) return <NewProfileDialog userId={userId} onCreated={refresh} onBack={() => setAdding(false)} />;

  const remove = async (p: ProfileDto) => {
    try {
      await (userId ? prismClient.deleteUserProfile(userId, p.id) : prismClient.deleteProfile(p.id));
      await refresh();
    } catch (err) {
      setError(errorText(err));
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Profiles"
      closeTestId="close-profiles-dialog"
      data-testid="profiles-dialog"
      error={error}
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
                <IconButton icon={Trash2} label={`Delete ${p.name}`} size="sm" onClick={() => void remove(p)} data-testid={`delete-profile-${p.name}`} />
              }
            />
          ))}
        </List>
      )}
    </Dialog>
  );
}
