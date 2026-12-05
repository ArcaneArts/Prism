import { useState } from "react";
import { BookOpen, Film, Headphones, Users } from "lucide-react";
import type { UserDto } from "@prism/api-client";
import { Button, EmptyState, List, ListRow } from "@prism/ui";
import { PendingSection, UploadSection } from "../import";
import { ManageProfilesDialog, ProfileAvatar, profileKind } from "../profiles";
import { useProfiles } from "../../lib/queries";

const role = (user: UserDto) => (user.is_owner ? "Owner" : user.is_admin ? "Admin" : "Member");

/** Who is signed in, and the profiles on the account. */
function GeneralSettings({ user }: { user: UserDto }) {
  const data = useProfiles().data;
  const [manage, setManage] = useState(false);
  const profiles = data?.profiles ?? [];
  const activeId = data?.active_profile_id ?? null;

  return (
    <div className="space-y-8" data-testid="settings-general">
      <List title="Account">
        <ListRow
          leading={<ProfileAvatar name={user.display_name} size="lg" />}
          title={user.display_name}
          detail={`@${user.username} · ${role(user)}`}
          data-testid="settings-account"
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
          leading={<ProfileAvatar name={user.display_name} size="lg" />}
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
