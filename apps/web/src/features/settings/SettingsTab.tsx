import { useState } from "react";
import { AudioLines, Contrast, Film, Gauge, History, Pencil, SkipForward, SunMoon, Tv, Users } from "lucide-react";
import type { UserDto } from "@prism/api-client";
import { Button, List, ListRow, Segmented, Switch, errorText, toast } from "@prism/ui";
import { ActivitySection, PendingSection, UploadSection } from "../import";
import { OfflineSection, type OpenDownload } from "../offline";
import { ManageProfilesDialog, ProfileAvatar, profileKind } from "../profiles";
import { LinkDeviceDialog } from "../tv";
import { AppearanceDialog } from "../../components/AppearanceDialog";
import { usePlaybackPreferences } from "../../components/SkipMarkerOverlay";
import { artUrl } from "../detail/parts";
import { openMyProfile } from "../../lib/detailStore";
import {
  getDevicePlaybackPref, getStreamingLimit, setDevicePlaybackPref, setStreamingLimit, type DevicePlaybackPref, type QualityScope,
} from "../../lib/devicePlaybackPrefs";
import { useProfiles, useServerInfo } from "../../lib/queries";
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

const NORMALIZATION: { id: string; label: string }[] = [
  { id: "track", label: "Track" },
  { id: "album", label: "Album" },
  { id: "off", label: "Off" },
];

function SettingIcon({ icon: Icon }: { icon: typeof Film }) {
  return (
    <span className="grid size-10 place-items-center rounded-full bg-tint-950 text-tint-300">
      <Icon className="size-5" />
    </span>
  );
}

/** Saves a playback preference for the account (every device), saying so if it couldn't. */
function useSavePref() {
  const { prefs, update } = usePlaybackPreferences();
  const save = (patch: Parameters<typeof update>[0]) =>
    update(patch).catch((err: unknown) => toast(`Couldn't save: ${errorText(err)}`, "error"));
  return { prefs, save };
}

function DevicePlaybackRow({ pref, icon, title, detail }: {
  pref: DevicePlaybackPref;
  icon: typeof Film;
  title: string;
  detail: string;
}) {
  const [enabled, setEnabled] = useState(() => getDevicePlaybackPref(pref));
  const id = `settings-${pref}`;
  return (
    <ListRow
      leading={<SettingIcon icon={icon} />}
      title={title}
      detail={<span id={`${id}-detail`} className="whitespace-normal">{detail}</span>}
      trailing={
        <Switch
          checked={enabled}
          onChange={(event) => {
            const next = event.currentTarget.checked;
            setEnabled(next);
            if (!setDevicePlaybackPref(pref, next)) toast("Couldn't save. This change lasts until you reload.", "error");
          }}
          aria-label={title}
          aria-describedby={`${id}-detail`}
          data-testid={id}
        />
      }
    />
  );
}

const QUALITIES: Record<QualityScope, { bps: number | null; label: string }[]> = {
  watch: [
    { bps: null, label: "Original" },
    { bps: 8_000_000, label: "8 Mbps" },
    { bps: 4_000_000, label: "4 Mbps" },
    { bps: 1_500_000, label: "1.5 Mbps" },
  ],
  listen: [
    { bps: null, label: "Original" },
    { bps: 256_000, label: "256 kbps" },
    { bps: 128_000, label: "128 kbps" },
  ],
};

/** Saves mobile data: the server converts what is above the choice. Counts from the next title. */
function QualityRow({ scope }: { scope: QualityScope }) {
  const [limit, setLimit] = useState(() => getStreamingLimit(scope));
  return (
    <ListRow
      leading={<SettingIcon icon={Gauge} />}
      title="Streaming quality"
      detail={<span className="whitespace-normal">Lower it to use less data on this device</span>}
      trailing={
        <Segmented
          options={QUALITIES[scope].map(({ bps, label }) => ({ value: String(bps), label, testid: `settings-quality-${bps}` }))}
          value={String(limit)}
          onChange={(value) => {
            const next = value === "null" ? null : Number(value);
            setLimit(next);
            if (!setStreamingLimit(scope, next)) toast("Couldn't save. This change lasts until you reload.", "error");
          }}
        />
      }
      data-testid="settings-quality"
    />
  );
}

function WatchSettings() {
  const serverUrl = useAuthStore((state) => state.serverUrl);
  const info = useServerInfo(serverUrl);
  const engine = usePlayerEnginePref();
  const { prefs, save } = useSavePref();
  return (
    <div className="space-y-8" data-testid="settings-watch">
      <List title="Playback">
        <ListRow
          leading={<SettingIcon icon={SkipForward} />}
          title="Skip intros"
          detail="Jump past a show's opening by itself"
          trailing={
            <Switch
              checked={prefs?.auto_skip_intro ?? false}
              disabled={!prefs}
              onChange={(e) => void save({ auto_skip_intro: e.currentTarget.checked })}
              aria-label="Skip intros"
              data-testid="settings-auto-skip-intro"
            />
          }
        />
        <ListRow
          leading={<SettingIcon icon={SkipForward} />}
          title="Skip credits"
          detail="Go on to what's next when credits roll"
          trailing={
            <Switch
              checked={prefs?.auto_skip_credits ?? false}
              disabled={!prefs}
              onChange={(e) => void save({ auto_skip_credits: e.currentTarget.checked })}
              aria-label="Skip credits"
              data-testid="settings-auto-skip-credits"
            />
          }
        />
        <QualityRow scope="watch" />
        {info.data?.supports_hdr_tone_mapping && (
          <DevicePlaybackRow
            pref="sdr"
            icon={Contrast}
            title="Convert HDR to SDR"
            detail="Use if HDR looks washed out on this device. HDR video streams through the worker."
          />
        )}
        {isDesktopRuntime() && (
          <ListRow
            leading={<SettingIcon icon={Film} />}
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
        )}
      </List>
    </div>
  );
}

/** Evening out loudness between songs (for the account). */
function ListenSettings() {
  const { prefs, save } = useSavePref();
  return (
    <div className="space-y-8" data-testid="settings-listen">
      <List title="Playback">
        <ListRow
          leading={<SettingIcon icon={AudioLines} />}
          title="Even out volume"
          detail="Per track, or keep an album's own dynamics"
          trailing={
            <Segmented
              options={NORMALIZATION.map((n) => ({ value: n.id, label: n.label, testid: `settings-normalization-${n.id}` }))}
              value={prefs?.normalization ?? "track"}
              onChange={(normalization) => void save({ normalization })}
            />
          }
          data-testid="settings-normalization"
        />
        <QualityRow scope="listen" />
      </List>
    </div>
  );
}

/** Who is signed in, the profiles on the account, and the theme on this device. */
function GeneralSettings({ user }: { user: UserDto }) {
  const data = useProfiles().data;
  const serverUrl = useAuthStore((state) => state.serverUrl);
  const info = useServerInfo(serverUrl);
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

      {info.data?.supports_audio_channel_limit && (
        <List title="Playback">
          <DevicePlaybackRow
            pref="stereo"
            icon={AudioLines}
            title="Mix surround to stereo"
            detail="Watch and Listen on this device"
          />
        </List>
      )}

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

/** Settings: General (the root), Offline, Watch, Listen, and Import (main profile only). */
export function SettingsTab({
  section,
  user,
  onPlayItem,
  onOpenBook,
}: {
  section: string;
  user: UserDto;
  onPlayItem: (item: { id: string; title: string; startPositionMs?: number }) => void;
  onOpenBook: OpenDownload["onOpenBook"];
}) {
  if (section === "offline") {
    return <OfflineSection onPlayVideo={onPlayItem} onOpenBook={onOpenBook} />;
  }
  if (section === "import") {
    return (
      <div className="space-y-10" data-testid="settings-import">
        {(user.is_admin || user.is_owner) && <ActivitySection />}
        <PendingSection onPlayItem={onPlayItem} />
        <UploadSection />
      </div>
    );
  }
  if (section === "watch") return <WatchSettings />;
  if (section === "listen") return <ListenSettings />;
  return <GeneralSettings user={user} />;
}
