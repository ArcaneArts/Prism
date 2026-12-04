import { useState } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Baby, ChevronDown, Lock, Trash2, UserRound, X } from "lucide-react";
import type { ProfileDto } from "@prism/api-client";
import { Badge, Button, Card, Input } from "@prism/ui";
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
  const [open, setOpen] = useState(false);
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
      setOpen(false);
      // Nothing cached under the previous profile may leak into the new one.
      useAudioStore.getState().stop();
      await qc.resetQueries();
      onSwitched();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not switch profiles");
    } finally {
      setBusy(false);
    }
  };

  const choose = (profile: ProfileDto | null) => {
    if ((profile?.id ?? null) === activeId) {
      setOpen(false);
      return;
    }
    if (profile?.has_pin) setTarget({ profile, needs: "pin" });
    else if (isRestricted(active)) setTarget({ profile, needs: "password" });
    else void doSwitch(profile, null, null);
  };

  return (
    <div className="relative">
      <Button
        variant="outline"
        size="sm"
        onClick={() => setOpen((o) => !o)}
        data-testid="profile-switcher-btn"
        data-active-profile={active?.name ?? "main"}
      >
        {active?.is_kids ? <Baby className="h-4 w-4" /> : <UserRound className="h-4 w-4" />}
        <span className="max-w-[9rem] truncate">{active?.name ?? displayName}</span>
        <ChevronDown className="h-3.5 w-3.5" />
      </Button>

      {open && (
        <Card className="absolute right-0 mt-2 w-64 z-40 p-2 bg-zinc-950 border-zinc-800 space-y-1" data-testid="profile-menu">
          <button
            className="w-full flex items-center gap-2 rounded px-2 py-1.5 text-sm hover:bg-zinc-800 text-left"
            onClick={() => choose(null)}
            data-testid="profile-option-main"
          >
            <UserRound className="h-4 w-4" /> {displayName}
            {activeId === null && <Badge variant="secondary" className="ml-auto">Active</Badge>}
          </button>
          {profiles.map((p) => (
            <button
              key={p.id}
              className="w-full flex items-center gap-2 rounded px-2 py-1.5 text-sm hover:bg-zinc-800 text-left"
              onClick={() => choose(p)}
              data-testid={`profile-option-${p.name}`}
            >
              {p.is_kids ? <Baby className="h-4 w-4" /> : <UserRound className="h-4 w-4" />}
              <span className="truncate">{p.name}</span>
              {p.has_pin && <Lock className="h-3 w-3 text-muted-foreground" />}
              {p.max_content_rating && <Badge variant="outline">≤ {p.max_content_rating}</Badge>}
              {p.id === activeId && <Badge variant="secondary" className="ml-auto">Active</Badge>}
            </button>
          ))}
          {activeId === null && (
            <Button
              variant="ghost"
              size="sm"
              className="w-full justify-start"
              onClick={() => {
                setManage(true);
                setOpen(false);
              }}
              data-testid="manage-profiles-btn"
            >
              Manage profiles…
            </Button>
          )}
        </Card>
      )}

      {/* Portaled: the header's backdrop-filter would otherwise contain these fixed overlays. */}
      {target && createPortal(
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 pt-[max(1rem,env(safe-area-inset-top))] pb-[max(1rem,env(safe-area-inset-bottom))]">
          <Card className="w-full max-w-sm p-5 space-y-3 bg-zinc-950 border-zinc-800" data-testid="profile-unlock-dialog">
            <h3 className="font-semibold">
              Switch to {target.profile?.name ?? displayName}
            </h3>
            <form
              className="space-y-3"
              onSubmit={(e) => {
                e.preventDefault();
                void doSwitch(
                  target.profile,
                  target.needs === "pin" ? secret : null,
                  target.needs === "password" ? secret : null,
                );
              }}
            >
              <Input
                type="password"
                inputMode={target.needs === "pin" ? "numeric" : undefined}
                placeholder={target.needs === "pin" ? "PIN" : "Account password"}
                autoFocus
                value={secret}
                onChange={(e) => setSecret(e.target.value)}
                data-testid={target.needs === "pin" ? "profile-pin-input" : "profile-password-input"}
              />
              {error && (
                <p className="text-xs text-red-400" data-testid="profile-switch-error">
                  {error}
                </p>
              )}
              <div className="flex justify-end gap-2">
                <Button type="button" variant="ghost" size="sm" onClick={() => { setTarget(null); setSecret(""); setError(null); }}>
                  Cancel
                </Button>
                <Button type="submit" size="sm" disabled={busy || !secret} data-testid="profile-unlock-submit">
                  Switch
                </Button>
              </div>
            </form>
          </Card>
        </div>,
        document.body,
      )}

      {manage && createPortal(<ManageProfilesDialog profiles={profiles} onClose={() => setManage(false)} />, document.body)}
    </div>
  );
}

function ManageProfilesDialog({ profiles, onClose }: { profiles: ProfileDto[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [kids, setKids] = useState(true);
  const [rating, setRating] = useState("PG");
  const [bitrate, setBitrate] = useState<number | null>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["profiles"] });

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 pt-[max(1rem,env(safe-area-inset-top))] pb-[max(1rem,env(safe-area-inset-bottom))]">
      <Card className="w-full max-w-md p-5 space-y-4 bg-zinc-950 border-zinc-800" data-testid="profiles-dialog">
        <div className="flex items-center justify-between">
          <h3 className="font-semibold">Profiles</h3>
          <Button variant="ghost" size="icon" onClick={onClose} data-testid="close-profiles-dialog">
            <X className="h-4 w-4" />
          </Button>
        </div>
        <div className="space-y-1">
          {profiles.length === 0 && <p className="text-xs text-muted-foreground">No profiles yet.</p>}
          {profiles.map((p) => (
            <div key={p.id} className="flex items-center gap-2 text-sm" data-testid={`profile-row-${p.name}`}>
              {p.is_kids ? <Baby className="h-4 w-4" /> : <UserRound className="h-4 w-4" />}
              <span className="flex-1 truncate">{p.name}</span>
              {p.max_content_rating && <Badge variant="outline">≤ {p.max_content_rating}</Badge>}
              {p.max_bitrate_bps && <Badge variant="outline">{Math.round(p.max_bitrate_bps / 1000)} kbps</Badge>}
              <Button
                variant="ghost"
                size="icon"
                onClick={async () => {
                  await prismClient.deleteProfile(p.id);
                  await refresh();
                }}
                data-testid={`delete-profile-${p.name}`}
              >
                <Trash2 className="h-4 w-4" />
              </Button>
            </div>
          ))}
        </div>
        <form
          className="space-y-2 border-t border-zinc-800 pt-3"
          onSubmit={async (e) => {
            e.preventDefault();
            setError(null);
            try {
              await prismClient.createProfile({
                name,
                avatar: null,
                is_kids: kids,
                max_content_rating: rating || null,
                allow_unrated: kids ? false : true,
                max_bitrate_bps: bitrate,
                pin: pin || null,
              });
              setName("");
              setPin("");
              await refresh();
            } catch (err) {
              setError(err instanceof Error ? err.message : "Could not create profile");
            }
          }}
        >
          <Input placeholder="Profile name" value={name} onChange={(e) => setName(e.target.value)} data-testid="new-profile-name" />
          <label className="flex items-center gap-2 text-xs">
            <input
              type="checkbox"
              checked={kids}
              onChange={(e) => {
                setKids(e.target.checked);
                if (e.target.checked && !rating) setRating("PG");
              }}
              data-testid="new-profile-kids"
            />
            Kids profile (hides unrated titles)
          </label>
          <div className="flex gap-2">
            <select
              className="flex-1 rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
              value={rating}
              onChange={(e) => setRating(e.target.value)}
              data-testid="new-profile-rating"
            >
              {!kids && <option value="">No rating limit</option>}
              {RATINGS.map((r) => (
                <option key={r} value={r}>
                  Up to {r}
                </option>
              ))}
            </select>
            <select
              className="flex-1 rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
              value={bitrate ?? ""}
              onChange={(e) => setBitrate(e.target.value ? Number(e.target.value) : null)}
              data-testid="new-profile-bitrate"
            >
              {BITRATES.map((b) => (
                <option key={b.label} value={b.value ?? ""}>
                  {b.label}
                </option>
              ))}
            </select>
          </div>
          <Input
            placeholder="Optional PIN (4–8 digits)"
            inputMode="numeric"
            value={pin}
            onChange={(e) => setPin(e.target.value)}
            data-testid="new-profile-pin"
          />
          {error && (
            <p className="text-xs text-red-400" data-testid="profile-error">
              {error}
            </p>
          )}
          <Button type="submit" size="sm" disabled={!name.trim()} data-testid="create-profile-btn">
            Add profile
          </Button>
        </form>
      </Card>
    </div>
  );
}
