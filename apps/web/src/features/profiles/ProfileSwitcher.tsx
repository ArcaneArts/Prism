import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronsUpDown, Lock, LogOut, MonitorSmartphone, Plus, Server, Settings, UserRound, Users } from "lucide-react";
import type { ProfileDto, UserDto } from "@prism/api-client";
import { Menu, MenuItem, MenuLabel, MenuSeparator, cn, errorText, toast } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { openMyProfile } from "../../lib/detailStore";
import { serverLabel } from "../../lib/format";
import { relinkCarAccount } from "../../lib/mobileBridge";
import { queryKeys, useProfiles } from "../../lib/queries";
import { notifyProfileSwitch } from "../../lib/sessionView";
import { prismClient, useAuthStore, type OtherLogin } from "../../lib/store";
import { artUrl } from "../detail/parts";
import { useDownloads } from "../offline";
import { ManageProfilesDialog } from "./ManageProfilesDialog";
import { ProfileAvatar, profileKind } from "./ProfileAvatar";
import { LeaveServerDialog } from "./LeaveServerDialog";
import { UnlockDialog } from "./UnlockDialog";
import { isRestricted, type UnlockTarget } from "./shared";
import { rememberProgressProfile } from "../../lib/progressSync";
import { holdLaunchState } from "../../lib/resumeOnLaunch";

interface ProfileSwitcherProps {
  user: UserDto;
  /** Called after the active profile changed (the app resets its view). */
  onSwitched: () => void;
  onOpenSettings: () => void;
  onOpenPlayers: () => void;
  /** `offerOthers`: the sign-in screen may offer this device's other logins. */
  onSignOut: (options: { offerOthers: boolean }) => void;
  /**
   * `row`: avatar, name and profile kind across the sidebar footer (the menu opens from its left
   * edge). `avatar`: just the avatar, for the phone header (the menu lines up with its right edge).
   */
  variant?: "row" | "avatar";
}

const HOVER = "hover:bg-[color-mix(in_oklab,var(--color-foreground)_8%,transparent)]";
const OPEN = "aria-expanded:bg-[color-mix(in_oklab,var(--color-foreground)_10%,transparent)]";

/**
 * The account button. Its menu names who is browsing, switches to the main profile or a kids /
 * parental sub-profile (PIN / password gates), opens Settings, manages profiles, and signs out.
 */
export function ProfileSwitcher({ user, onSwitched, onOpenSettings, onOpenPlayers, onSignOut, variant = "row" }: ProfileSwitcherProps) {
  const displayName = user.display_name;
  const mainLook = { src: artUrl(user.avatar_artifact_id), color: user.color };
  const qc = useQueryClient();
  const profilesQuery = useProfiles();
  const [manage, setManage] = useState(false);
  const [target, setTarget] = useState<UnlockTarget | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const profiles = profilesQuery.data?.profiles ?? [];
  const activeId = profilesQuery.data?.active_profile_id ?? null;
  const active = profiles.find((p) => p.id === activeId) ?? null;
  const name = active?.name ?? displayName;
  const kind = profileKind(active, `@${user.username}`);
  // The main profile wears the account's picture and color.
  const look = active ? { kids: active.is_kids } : mainLook;

  const doSwitch = async (
    profile: ProfileDto | null, pin: string | null, password: string | null, onPinAccepted?: () => void,
  ) => {
    setBusy(true);
    setError(null);
    // Where this profile was is saved before the switch; clearing the app for the next isn't.
    const releaseLaunch = holdLaunchState();
    try {
      const res = await prismClient.selectProfile({ profile_id: profile?.id ?? null, pin, password });
      if (pin && profile && res.active_profile_id === profile.id && res.profiles.some((p) => p.id === profile.id && p.has_pin)) {
        onPinAccepted?.();
      }
      relinkCarAccount(res.active_profile_id ?? null);
      // Progress queued offline from here on belongs to the new profile.
      rememberProgressProfile(res.active_profile_id ?? null);
      notifyProfileSwitch();
      qc.setQueryData(queryKeys.profiles(), res);
      setTarget(null);
      // Nothing cached under the previous profile may leak into the new one. The app clears before
      // the queries reload, so the next profile's own state (restored as they do) isn't cleared.
      useAudioStore.getState().stop();
      onSwitched();
      await qc.resetQueries();
    } catch (err) {
      releaseLaunch();
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  const choose = (profile: ProfileDto | null) => {
    if ((profile?.id ?? null) === activeId) return;
    if (profile?.has_pin) setTarget({ profile, needs: "pin" });
    else if (isRestricted(active)) setTarget({ profile, needs: "password" });
    else void doSwitch(profile, null, null);
  };

  // The profiles one could switch to: everyone but whoever is browsing now.
  const others = profiles.filter((p) => p.id !== activeId);
  const canSwitchToMain = activeId !== null;

  // Another login needs no password, so a restricted profile isn't offered one.
  const free = profilesQuery.isSuccess && !isRestricted(active);
  const { loginId, others: servers, addServer, switchServer } = useAuthStore();
  const [leaving, setLeaving] = useState<{ to: OtherLogin | null } | null>(null);
  const downloads = useDownloads();
  const leave = (to: OtherLogin | null) => {
    setLeaving(null);
    (to ? switchServer(to) : addServer()).catch((failure) => toast(errorText(failure), "error"));
  };
  // A phone keeps downloads for one login at a time.
  const goToServer = window.__PRISM_PLATFORM__?.runtime === "mobile" && downloads.data?.length
    ? (to: OtherLogin | null) => setLeaving({ to })
    : leave;

  return (
    <>
      <Menu
        align={variant === "row" ? "start" : "end"}
        width={264}
        data-testid="profile-menu"
        trigger={(props) => (
          <button
            type="button"
            {...props}
            title={name}
            data-testid="profile-switcher-btn"
            data-active-profile={active?.name ?? "main"}
            aria-label={`Account: ${name}`}
            className={cn(
              "flex items-center rounded-lg text-left outline-none transition-colors focus-visible:ring-2 focus-visible:ring-tint-400/60",
              HOVER,
              OPEN,
              variant === "row" ? "w-full gap-2.5 px-2 py-1.5" : "size-10 justify-center rounded-full",
            )}
          >
            <ProfileAvatar name={name} {...look} />
            {variant === "row" && (
              <>
                <span className="min-w-0 flex-1 leading-tight">
                  <span className="block truncate text-sm font-medium">{name}</span>
                  <span className="block truncate text-xs text-muted-foreground">{kind}</span>
                </span>
                <ChevronsUpDown className="size-4 shrink-0 text-muted-foreground" />
              </>
            )}
          </button>
        )}
      >
        <div className="flex items-center gap-3 px-3 pb-2 pt-2.5" data-testid="profile-menu-header">
          <ProfileAvatar name={name} {...look} size="lg" />
          <div className="min-w-0 leading-tight">
            <div className="truncate text-sm font-semibold">{name}</div>
            <div className="truncate text-xs text-muted-foreground">{active ? `${kind} · ${displayName}` : kind}</div>
          </div>
        </div>

        {(canSwitchToMain || others.length > 0) && (
          <>
            <MenuSeparator />
            <MenuLabel>Switch to</MenuLabel>
            {canSwitchToMain && (
              <MenuItem
                leading={<ProfileAvatar name={displayName} {...mainLook} size="sm" />}
                onSelect={() => choose(null)}
                data-testid="profile-option-main"
              >
                {displayName}
              </MenuItem>
            )}
            {others.map((p) => (
              <MenuItem
                key={p.id}
                leading={<ProfileAvatar name={p.name} kids={p.is_kids} size="sm" />}
                onSelect={() => choose(p)}
                data-testid={`profile-option-${p.name}`}
                trailing={
                  <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                    {p.max_content_rating && <span>≤ {p.max_content_rating}</span>}
                    {p.has_pin && <Lock className="size-3" aria-label="PIN" />}
                  </span>
                }
              >
                {p.name}
              </MenuItem>
            ))}
          </>
        )}

        <MenuSeparator />
        <MenuItem icon={UserRound} onSelect={openMyProfile} data-testid="open-profile-btn">
          Profile
        </MenuItem>
        <MenuItem icon={MonitorSmartphone} onSelect={onOpenPlayers} data-testid="open-players-btn">
          Playing on devices
        </MenuItem>
        <MenuItem icon={Settings} onSelect={onOpenSettings} data-testid="open-settings-btn">
          Settings
        </MenuItem>
        {activeId === null && (
          <MenuItem icon={Users} onSelect={() => setManage(true)} data-testid="manage-profiles-btn">
            Manage profiles
          </MenuItem>
        )}
        {free && (
          <>
            <MenuSeparator />
            {servers.map((login) => (
              <MenuItem
                key={`${login.serverUrl} ${login.user.id}`}
                icon={Server}
                onSelect={() => goToServer(login)}
                trailing={<span className="max-w-24 truncate text-[11px] text-muted-foreground">{login.user.display_name}</span>}
                data-testid="switch-server"
              >
                {serverLabel(login)}
              </MenuItem>
            ))}
            <MenuItem icon={Plus} onSelect={() => goToServer(null)} data-testid="add-server">
              Add a server
            </MenuItem>
          </>
        )}
        <MenuSeparator />
        <MenuItem icon={LogOut} tone="danger" onSelect={() => onSignOut({ offerOthers: free })} data-testid="sign-out-btn">
          Sign out
        </MenuItem>
      </Menu>

      <UnlockDialog
        key={target ? `${loginId}-${target.profile?.id ?? "main"}-${target.needs}` : "closed"}
        loginId={loginId}
        target={target}
        mainName={displayName}
        busy={busy}
        error={error}
        onChangeMethod={() => {
          if (!target?.profile?.has_pin) return;
          setError(null);
          setTarget({ profile: target.profile, needs: target.needs === "pin" ? "password" : "pin" });
        }}
        onSubmit={(secret, onPinAccepted) => {
          if (!target) return;
          if (target.needs === "pin") void doSwitch(target.profile, secret, null, onPinAccepted);
          else void doSwitch(target.profile, null, secret);
        }}
        onClose={() => {
          setTarget(null);
          setError(null);
        }}
      />

      {manage && <ManageProfilesDialog profiles={profiles} onClose={() => setManage(false)} />}
      {leaving && <LeaveServerDialog onLeave={() => leave(leaving.to)} onClose={() => setLeaving(null)} />}
    </>
  );
}
