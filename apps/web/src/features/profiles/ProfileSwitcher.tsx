import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Baby, ChevronDown, Lock, Settings2, UserRound } from "lucide-react";
import type { ProfileDto } from "@prism/api-client";
import { Badge, Button, Menu, MenuItem, MenuSeparator, errorText } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { queryKeys, useProfiles } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { ManageProfilesDialog } from "./ManageProfilesDialog";
import { UnlockDialog } from "./UnlockDialog";
import { isRestricted, type UnlockTarget } from "./shared";

interface ProfileSwitcherProps {
  displayName: string;
  /** Called after the active profile changed (the app resets its view). */
  onSwitched: () => void;
}

/** Header profile switcher: main profile + kids/parental sub-profiles, PIN / password gates. */
export function ProfileSwitcher({ displayName, onSwitched }: ProfileSwitcherProps) {
  const qc = useQueryClient();
  const profilesQuery = useProfiles();
  const [manage, setManage] = useState(false);
  const [target, setTarget] = useState<UnlockTarget | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const profiles = profilesQuery.data?.profiles ?? [];
  const activeId = profilesQuery.data?.active_profile_id ?? null;
  const active = profiles.find((p) => p.id === activeId) ?? null;

  const doSwitch = async (profile: ProfileDto | null, pin: string | null, password: string | null) => {
    setBusy(true);
    setError(null);
    try {
      const res = await prismClient.selectProfile({ profile_id: profile?.id ?? null, pin, password });
      qc.setQueryData(queryKeys.profiles(), res);
      setTarget(null);
      // Nothing cached under the previous profile may leak into the new one.
      useAudioStore.getState().stop();
      await qc.resetQueries();
      onSwitched();
    } catch (err) {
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

  return (
    <>
      <Menu
        align="end"
        width={256}
        data-testid="profile-menu"
        trigger={(props) => (
          <Button
            {...props}
            variant="outline"
            size="sm"
            data-testid="profile-switcher-btn"
            data-active-profile={active?.name ?? "main"}
            aria-label={`Profile: ${active?.name ?? displayName}`}
          >
            {active?.is_kids ? <Baby className="h-4 w-4" /> : <UserRound className="h-4 w-4" />}
            <span className="hidden max-w-[9rem] truncate sm:inline">{active?.name ?? displayName}</span>
            <ChevronDown className="hidden h-3.5 w-3.5 sm:block" />
          </Button>
        )}
      >
        <MenuItem icon={UserRound} selected={activeId === null} onSelect={() => choose(null)} data-testid="profile-option-main">
          {displayName}
        </MenuItem>
        {profiles.map((p) => (
          <MenuItem
            key={p.id}
            icon={p.is_kids ? Baby : UserRound}
            selected={p.id === activeId}
            onSelect={() => choose(p)}
            data-testid={`profile-option-${p.name}`}
            trailing={
              <>
                {p.has_pin && <Lock className="h-3 w-3 text-muted-foreground" />}
                {p.max_content_rating && <Badge variant="outline">≤ {p.max_content_rating}</Badge>}
              </>
            }
          >
            {p.name}
          </MenuItem>
        ))}
        {activeId === null && (
          <>
            <MenuSeparator />
            <MenuItem icon={Settings2} onSelect={() => setManage(true)} data-testid="manage-profiles-btn">
              Manage profiles
            </MenuItem>
          </>
        )}
      </Menu>

      <UnlockDialog
        key={target ? `${target.profile?.id ?? "main"}-${target.needs}` : "closed"}
        target={target}
        mainName={displayName}
        busy={busy}
        error={error}
        onSubmit={(secret) => {
          if (!target) return;
          void doSwitch(target.profile, target.needs === "pin" ? secret : null, target.needs === "password" ? secret : null);
        }}
        onClose={() => {
          setTarget(null);
          setError(null);
        }}
      />

      {manage && <ManageProfilesDialog profiles={profiles} onClose={() => setManage(false)} />}
    </>
  );
}
