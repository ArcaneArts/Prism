import { useState } from "react";
import { BookOpen, Film, Headphones, History, Pencil, SunMoon, Tv, Users } from "lucide-react";
import type { UserDto } from "@prism/api-client";
import { Button, EmptyState, List, ListRow, Segmented, Switch } from "@prism/ui";
import { ActivitySection, PendingSection, UploadSection } from "../import";
import { OfflineSection } from "../offline";
import { ManageProfilesDialog, ProfileAvatar, profileKind } from "../profiles";
import { LinkDeviceDialog } from "../tv";
import { AppearanceDialog } from "../../components/AppearanceDialog";
import { artUrl } from "../detail/parts";
import { openMyProfile } from "../../lib/detailStore";
import { useProfiles } from "../../lib/queries";
import { setThemePref, useThemePref, type ThemePref } from "../../lib/theme";
import { setResumeOnLaunch, useResumeOnLaunchPref } from "../../lib/resumeOnLaunch";
import {
  isDesktopRuntime,
  setPlayerEnginePref,
  usePlayerEnginePref,
} from "../../lib/playerEnginePref";
import type { PlayerEngineKind } from "@prism/player";
import { prismClient, useAuthStore } from "../../lib/store";

const role = (user: UserDto) => (user.is_owner ? "Owner" : user.is_admin ? "Admin" : "Member");

const THEMES: { id: ThemePref; label: string }[] = [
  { id: "light", label: "Light" },
  { id: "dark", label: "Dark" },
  { id: "system", label: "System" },
];

const ENGINES: { id: PlayerEngineKind; label: string }[] = [
  { id: "html5", label: "HTML5" },
  { id: "mpv", label: "mpv" },
];

function WatchSettings() {
  const engine = usePlayerEnginePref();
  return (
    <div className="space-y-8" data-testid="settings-watch">
      <List title="Playback">
        <ListRow
          leading={
            <span className="grid size-10 place-items-center rounded-full bg-tint-950 text-tint-300">
              <Film className="size-5" />
            </span>
          }
          title="Player engine"
          detail="mpv plays HEVC, AV1 and MKV directly"
          trailing={
            <Segmented
              options={ENGINES.map((e) => ({
                value: e.id,
                label: e.label,
                testid: `settings-engine-${e.id}`,
              }))}
              value={engine}
              onChange={setPlayerEnginePref}
            />
          }
          data-testid="settings-playback-engine"
        />
      </List>
    </div>
  );
}

/** Who is signed in, the profiles on the account, and the theme on this device. */
function GeneralSettings({ user }: { user: UserDto }) {
  const data = useProfiles().data;
  const [manage, setManage] = useState(false);
  const [editing, setEditing] = useState(false);
  const [linking, setLinking] = useState(false);
  const setUser = useAuthStore((s) => s.setUser);
  const look = { src: artUrl(user.avatar_artifact_id), color: user.color };
  const profiles = data?.profiles ?? [];
  const activeId = data?.active_profile_id ?? null;
  const theme = useThemePref();
  const resume = useResumeOnLaunchPref();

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
        <ListRow
          icon={Tv}
          title="Link a TV or device"
          detail="Approve an 8-character code shown on a TV"
          onClick={() => setLinking(true)}
          data-testid="settings-link-device"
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

      <List title="Appearance">
        <ListRow
          leading={
            <span className="grid size-10 place-items-center rounded-full bg-tint-950 text-tint-300">
              <SunMoon className="size-5" />
            </span>
          }
          title="Theme"
          detail="System follows this device"
          trailing={<Segmented options={THEMES.map((t) => ({ value: t.id, label: t.label, testid: `settings-theme-${t.id}` }))} value={theme} onChange={setThemePref} />}
          data-testid="settings-theme-row"
        />
      </List>

      <List title="Startup">
        <ListRow
          leading={
            <span className="grid size-10 place-items-center rounded-full bg-tint-950 text-tint-300">
              <History className="size-5" />
            </span>
          }
          title="Open where I left off"
          detail="Reopen the page, player or book"
          trailing={
            <Switch
              checked={resume}
              onChange={(e) => setResumeOnLaunch(e.currentTarget.checked)}
              aria-label="Open where I left off"
              data-testid="settings-resume-on-launch"
            />
          }
        />
      </List>

      {manage && <ManageProfilesDialog profiles={profiles} onClose={() => setManage(false)} />}
      {linking && <LinkDeviceDialog onClose={() => setLinking(false)} />}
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
  if (section === "offline") {
    return <OfflineSection />;
  }
  if (section === "import") {
    return (
      <div className="space-y-10" data-testid="settings-import">
        <ActivitySection />
        <PendingSection onPlayItem={onPlayItem} />
        <UploadSection />
      </div>
    );
  }
  if (section === "watch" && isDesktopRuntime()) {
    return <WatchSettings />;
  }
  const page = MODE_PAGES[section];
  if (page) {
    return (
      <EmptyState icon={page.icon} title={`No ${page.label} settings yet`} testid={`settings-${section}`} />
    );
  }
  return <GeneralSettings user={user} />;
}
