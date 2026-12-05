import { useState } from "react";
import { BookOpen, Film, Headphones, Pencil, Users } from "lucide-react";
import type { UserDto } from "@prism/api-client";
import { Button, EmptyState, List, ListRow } from "@prism/ui";
import { ActivitySection, PendingSection, UploadSection } from "../import";
import { ManageProfilesDialog, ProfileAvatar, profileKind } from "../profiles";
import { AppearanceDialog } from "../../components/AppearanceDialog";
import { artUrl } from "../detail/parts";
import { openMyProfile } from "../../lib/detailStore";
import { useProfiles } from "../../lib/queries";
import { prismClient, useAuthStore } from "../../lib/store";

const role = (user: UserDto) => (user.is_owner ? "Owner" : user.is_admin ? "Admin" : "Member");

/** Who is signed in, and the profiles on the account. */
function GeneralSettings({ user }: { user: UserDto }) {
  const data = useProfiles().data;
  const [manage, setManage] = useState(false);
  const [editing, setEditing] = useState(false);
  const setUser = useAuthStore((s) => s.setUser);
  const look = { src: artUrl(user.avatar_artifact_id), color: user.color };
  const profiles = data?.profiles ?? [];
  const activeId = data?.active_profile_id ?? null;

  return (
    <div className="space-y-8" data-testid="settings-general">
      <List title="Account">
        <ListRow
          leading={<ProfileAvatar name={user.display_name} {...look} size="lg" />}
          title={user.display_name}
          detail={`@${user.username} · ${role(user)}`}
          onClick={openMyProfile}
          data-testid="settings-account"
          trailing={
            activeId === null && (
              <Button size="sm" variant="ghost" onClick={() => setEditing(true)} data-testid="settings-edit-account">
                <Pencil className="size-4" />
                Edit
              </Button>
            )
          }
        />
      </List>

      <List
        title="Profiles"
        action={
          activeId === null && (
            <Button size="sm" variant="ghost" onClick={() => setManage(true)} data-testid="settings-manage-profiles">
              <Users className="size-4" />
              Manage
            </Button>
          )
        }
      >
        <ListRow
          leading={<ProfileAvatar name={user.display_name} {...look} size="lg" />}
          title={user.display_name}
          detail="Main profile"
          active={activeId === null}
        />
        {profiles.map((p) => (
          <ListRow
            key={p.id}
            leading={<ProfileAvatar name={p.name} kids={p.is_kids} size="lg" />}
            title={p.name}
            detail={profileKind(p, "Profile")}
            active={p.id === activeId}
          />
        ))}
      </List>

      {manage && <ManageProfilesDialog profiles={profiles} onClose={() => setManage(false)} />}
      {editing && (
        <AppearanceDialog
          title="Edit account"
          nameLabel="Display name"
          initial={{ name: user.display_name, picture: user.avatar_artifact_id ?? null, color: user.color ?? null }}
          preview={(p) => <ProfileAvatar name={p.name} src={p.src} color={p.color} size="xl" />}
          onSave={async (next) => {
            setUser(
              await prismClient.updateMe({ display_name: next.name, avatar_artifact_id: next.picture, color: next.color }),
            );
          }}
          onClose={() => setEditing(false)}
        />
      )}
    </div>
  );
}

/** Watch, Listen and Read each get their own page here; their options land as they're built. */
const MODE_PAGES: Record<string, { label: string; icon: typeof Film }> = {
  watch: { label: "Watch", icon: Film },
  listen: { label: "Listen", icon: Headphones },
  read: { label: "Read", icon: BookOpen },
};

/** Settings: General (the root), per-mode pages, and Import (main profile only). */
export function SettingsTab({
  section,
  user,
  onPlayItem,
}: {
  section: string;
  user: UserDto;
  onPlayItem: (item: { id: string; title: string }) => void;
}) {
  if (section === "import") {
    return (
      <div className="space-y-10" data-testid="settings-import">
        <ActivitySection />
        <PendingSection onPlayItem={onPlayItem} />
        <UploadSection />
      </div>
    );
  }
  const page = MODE_PAGES[section];
  if (page) {
    return (
      <EmptyState icon={page.icon} title={`No ${page.label} settings yet`} testid={`settings-${section}`} />
    );
  }
  return <GeneralSettings user={user} />;
}
