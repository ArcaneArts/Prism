import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { KeyRound, Lock, Pencil, Trash2, UserRound, Users } from "lucide-react";
import type { UserDto } from "@prism/api-client";
import { Button, EmptyState, List, ListRow, Skeleton, toast } from "@prism/ui";
import { AppearanceDialog } from "../../../components/AppearanceDialog";
import { goBack } from "../../../lib/detailStore";
import { queryKeys, useUser, useUserActivity, useUserProfiles, useUserSessions } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { ActivitySection } from "../../account/ActivitySection";
import { DevicesSection } from "../../account/DevicesSection";
import { PasswordDialog } from "../../account/PasswordDialog";
import { PresenceLabel } from "../../account/Presence";
import { joined, roleOf } from "../../account/format";
import { DetailFrame, DetailHero, HeroSkeleton } from "../../detail/DetailHero";
import { DetailBody, DetailSection, HeroIconButton, artUrl } from "../../detail/parts";
import { ManageProfilesDialog, ProfileAvatar } from "../../profiles";
import { RemoveDialog } from "../shared";
import { AccessSection, LibrariesSection } from "./UserAccess";

type Open = "edit" | "password" | "delete" | "profiles" | null;

/**
 * A user's page, in their color (chosen, else their picture's, else the app's violet): what
 * they're doing now, their role, access and limits, devices, sub-profiles and activity. The owner
 * can't be deleted, and neither can you.
 */
export function UserPage({ id }: { id: string }) {
  const qc = useQueryClient();
  const query = useUser(id);
  const user = query.data;
  const activity = useUserActivity(id).data;
  const me = useAuthStore((s) => s.user);
  const setUser = useAuthStore((s) => s.setUser);
  const [open, setOpen] = useState<Open>(null);
  if (query.isError) return <EmptyState icon={UserRound} title="This user is gone" />;
  if (!user) return <HeroSkeleton />;
  const picture = artUrl(user.avatar_artifact_id);
  const close = () => setOpen(null);
  const refresh = () => qc.invalidateQueries({ queryKey: queryKeys.admin.users() });
  const deletable = !user.is_owner && user.id !== me?.id;

  return (
    <DetailFrame accentFrom={picture} color={user.color} testid="user-page">
      <DetailHero
        kicker={roleOf(user)}
        title={user.display_name}
        cover={picture}
        coverShape="circle"
        placeholder={<ProfileAvatar name={user.display_name} color={user.color} className="size-full text-7xl" />}
        meta={[`@${user.username}`, <PresenceLabel key="p" user={user} />, joined(user.created_at)]}
        actions={
          <>
            <HeroIconButton icon={Pencil} label="Edit" onClick={() => setOpen("edit")} testid="user-edit" />
            <HeroIconButton icon={KeyRound} label="New password" onClick={() => setOpen("password")} testid="user-password" />
            {deletable && <HeroIconButton icon={Trash2} label="Delete" onClick={() => setOpen("delete")} testid="user-delete" />}
          </>
        }
      />
      <DetailBody>
        <AccessSection user={user} />
        <LibrariesSection user={user} />
        <UserDevices user={user} />
        <UserProfiles user={user} onManage={() => setOpen("profiles")} />
        <ActivitySection activity={activity} />
      </DetailBody>

      {open === "edit" && (
        <AppearanceDialog
          title={`Edit ${user.display_name}`}
          nameLabel="Display name"
          initial={{ name: user.display_name, picture: user.avatar_artifact_id ?? null, color: user.color ?? null }}
          preview={(p) => <ProfileAvatar name={p.name} src={p.src} color={p.color} size="xl" />}
          onSave={async (next) => {
            const saved = await prismClient.updateUserAppearance(user.id, {
              display_name: next.name,
              avatar_artifact_id: next.picture,
              color: next.color,
            });
            if (me?.id === saved.id) setUser(saved);
            await refresh();
          }}
          onClose={close}
        />
      )}
      {open === "password" && (
        <PasswordDialog
          mode="reset"
          name={user.display_name}
          save={async (_, next) => {
            await prismClient.updateUser(user.id, { password: next });
            await refresh();
            toast(`${user.display_name} has a new password`);
          }}
          onClose={close}
        />
      )}
      {open === "delete" && (
        <RemoveDialog
          title={`Delete ${user.display_name}?`}
          testid="user-remove"
          uploadTarget="account"
          onClose={close}
          remove={async () => {
            await prismClient.deleteUser(user.id);
            goBack();
            qc.removeQueries({ queryKey: queryKeys.admin.user(user.id) });
            await refresh();
            toast(`${user.display_name} deleted`);
          }}
        >
          <p>Their profiles, history, playlists and devices go too. This can't be undone.</p>
        </RemoveDialog>
      )}
      {open === "profiles" && <ProfilesDialog user={user} onClose={close} />}
    </DetailFrame>
  );
}

function UserDevices({ user }: { user: UserDto }) {
  const qc = useQueryClient();
  const sessions = useUserSessions(user.id).data;
  const refresh = () => qc.invalidateQueries({ queryKey: queryKeys.admin.users() });
  return (
    <DevicesSection
      sessions={sessions}
      onRevoke={async (s) => {
        await prismClient.revokeUserSession(user.id, s.id);
        await refresh();
      }}
      onRevokeAll={async () => {
        await prismClient.revokeAllUserSessions(user.id);
        await refresh();
      }}
    />
  );
}

/** The sub-profiles on the account; "Manage" adds and removes them. */
function UserProfiles({ user, onManage }: { user: UserDto; onManage: () => void }) {
  const profiles = useUserProfiles(user.id).data;
  return (
    <DetailSection
      title="Profiles"
      testid="user-profiles"
      action={
        <Button size="sm" variant="ghost" onClick={onManage} data-testid="user-manage-profiles">
          <Users className="size-4" /> Manage
        </Button>
      }
    >
      {!profiles ? (
        <Skeleton className="h-14" />
      ) : profiles.length === 0 ? (
        <p className="text-sm text-muted-foreground">Only the main profile.</p>
      ) : (
        <List className="prism-stagger">
          {profiles.map((p) => (
            <ListRow
              key={p.id}
              leading={<ProfileAvatar name={p.name} kids={p.is_kids} size="lg" />}
              title={
                <>
                  {p.name}
                  {p.has_pin && <Lock className="size-3 text-muted-foreground" aria-label="PIN" />}
                </>
              }
              detail={[p.is_kids ? "Kids" : "Profile", p.max_content_rating && `Up to ${p.max_content_rating}`].filter(Boolean).join(" · ")}
              data-testid={`user-profile-${p.name}`}
            />
          ))}
        </List>
      )}
    </DetailSection>
  );
}

function ProfilesDialog({ user, onClose }: { user: UserDto; onClose: () => void }) {
  const profiles = useUserProfiles(user.id).data ?? [];
  return <ManageProfilesDialog profiles={profiles} userId={user.id} onClose={onClose} />;
}
