import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Baby, ChevronDown, Lock, Plus, Settings2, Trash2, UserRound } from "lucide-react";
import type { ProfileDto } from "@prism/api-client";
import {
  Badge,
  Button,
  Dialog,
  Field,
  IconButton,
  Input,
  List,
  ListRow,
  Menu,
  MenuItem,
  MenuSeparator,
  Select,
  Switch,
  errorText,
} from "@prism/ui";
import { useAudioStore } from "../lib/audioStore";
import { prismClient } from "../lib/store";

const RATINGS = ["TV-Y", "G", "TV-G", "PG", "TV-PG", "PG-13", "TV-14", "R", "TV-MA"];
const BITRATES: { label: string; value: number | null }[] = [
  { label: "No cap", value: null },
  { label: "500 kbps", value: 500_000 },
  { label: "1.5 Mbps", value: 1_500_000 },
  { label: "4 Mbps", value: 4_000_000 },
  { label: "8 Mbps", value: 8_000_000 },
];

export function useRestrictions() {
  return useQuery({ queryKey: ["restrictions"], queryFn: () => prismClient.getRestrictions(), staleTime: 30_000 });
}

const isRestricted = (p: ProfileDto | null | undefined) =>
  Boolean(p && (p.is_kids || p.max_content_rating || p.max_bitrate_bps));

type Target = { profile: ProfileDto | null; needs: "pin" | "password" };

interface ProfileSwitcherProps {
  displayName: string;
  /** Called after the active profile changed (the app resets its view). */
  onSwitched: () => void;
}

/** Header profile switcher: main profile + kids/parental sub-profiles, PIN / password gates. */
export function ProfileSwitcher({ displayName, onSwitched }: ProfileSwitcherProps) {
  const qc = useQueryClient();
  const profilesQuery = useQuery({ queryKey: ["profiles"], queryFn: () => prismClient.listProfiles() });
  const [manage, setManage] = useState(false);
  const [target, setTarget] = useState<Target | null>(null);
  const [secret, setSecret] = useState("");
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
      qc.setQueryData(["profiles"], res);
      setTarget(null);
      setSecret("");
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

  const cancelUnlock = () => {
    setTarget(null);
    setSecret("");
    setError(null);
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

      <Dialog
        open={target !== null}
        onClose={cancelUnlock}
        size="sm"
        title={`Switch to ${target?.profile?.name ?? displayName}`}
        error={error}
        errorTestId="profile-switch-error"
        data-testid="profile-unlock-dialog"
        onSubmit={() => {
          if (!target) return;
          void doSwitch(target.profile, target.needs === "pin" ? secret : null, target.needs === "password" ? secret : null);
        }}
        footer={
          <>
            <Button type="button" variant="ghost" size="sm" onClick={cancelUnlock}>
              Cancel
            </Button>
            <Button type="submit" size="sm" disabled={busy || !secret} data-testid="profile-unlock-submit">
              Switch
            </Button>
          </>
        }
      >
        <Input
          type="password"
          inputMode={target?.needs === "pin" ? "numeric" : undefined}
          placeholder={target?.needs === "pin" ? "PIN" : "Account password"}
          value={secret}
          onChange={(e) => setSecret(e.target.value)}
          data-testid={target?.needs === "pin" ? "profile-pin-input" : "profile-password-input"}
        />
      </Dialog>

      {manage && <ManageProfilesDialog profiles={profiles} onClose={() => setManage(false)} />}
    </>
  );
}

function ManageProfilesDialog({ profiles, onClose }: { profiles: ProfileDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [kids, setKids] = useState(true);
  const [rating, setRating] = useState("PG");
  const [bitrate, setBitrate] = useState<number | null>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["profiles"] });

  if (adding) {
    return (
      <Dialog
        open
        onClose={() => setAdding(false)}
        title="New profile"
        error={error}
        errorTestId="profile-error"
        data-testid="profiles-dialog"
        onSubmit={async () => {
          setError(null);
          try {
            await prismClient.createProfile({
              name: name.trim(),
              avatar: null,
              is_kids: kids,
              max_content_rating: rating || null,
              allow_unrated: !kids,
              max_bitrate_bps: bitrate,
              pin: pin || null,
            });
            setName("");
            setPin("");
            await refresh();
            setAdding(false);
          } catch (err) {
            setError(errorText(err));
          }
        }}
        footer={
          <>
            <Button type="button" variant="ghost" size="sm" onClick={() => setAdding(false)}>
              Back
            </Button>
            <Button type="submit" size="sm" disabled={!name.trim()} data-testid="create-profile-btn">
              Add profile
            </Button>
          </>
        }
      >
        <Field label="Name">
          <Input value={name} onChange={(e) => setName(e.target.value)} data-testid="new-profile-name" />
        </Field>
        <Switch
          label="Kids profile"
          hint="Hides unrated titles"
          checked={kids}
          onChange={(e) => {
            setKids(e.target.checked);
            if (e.target.checked && !rating) setRating("PG");
          }}
          data-testid="new-profile-kids"
        />
        <div className="grid grid-cols-2 gap-3">
          <Field label="Ratings">
            <Select value={rating} onChange={(e) => setRating(e.target.value)} data-testid="new-profile-rating">
              {!kids && <option value="">Any</option>}
              {RATINGS.map((r) => (
                <option key={r} value={r}>
                  Up to {r}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Streaming quality">
            <Select value={bitrate ?? ""} onChange={(e) => setBitrate(e.target.value ? Number(e.target.value) : null)} data-testid="new-profile-bitrate">
              {BITRATES.map((b) => (
                <option key={b.label} value={b.value ?? ""}>
                  {b.label}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <Field label="PIN" hint="Optional, 4–8 digits">
          <Input inputMode="numeric" value={pin} onChange={(e) => setPin(e.target.value)} data-testid="new-profile-pin" />
        </Field>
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
              leading={p.is_kids ? <Baby className="h-4 w-4" /> : <UserRound className="h-4 w-4" />}
              title={
                <>
                  {p.name}
                  {p.has_pin && <Lock className="h-3 w-3 text-muted-foreground" />}
                </>
              }
              detail={[p.max_content_rating && `Up to ${p.max_content_rating}`, p.max_bitrate_bps && `${Math.round(p.max_bitrate_bps / 1000)} kbps`]
                .filter(Boolean)
                .join(" · ")}
              data-testid={`profile-row-${p.name}`}
              trailing={
                <IconButton
                  icon={Trash2}
                  label={`Delete ${p.name}`}
                  size="sm"
                  onClick={async () => {
                    try {
                      await prismClient.deleteProfile(p.id);
                      await refresh();
                    } catch (err) {
                      setError(errorText(err));
                    }
                  }}
                  data-testid={`delete-profile-${p.name}`}
                />
              }
            />
          ))}
        </List>
      )}
    </Dialog>
  );
}
