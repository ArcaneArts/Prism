import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { KeyRound, Pencil } from "lucide-react";
import { toast } from "@prism/ui";
import { AppearanceDialog } from "../../components/AppearanceDialog";
import { queryKeys, useMyActivity, useMySessions, useProfiles } from "../../lib/queries";
import { prismClient, useAuthStore } from "../../lib/store";
import { DetailFrame, DetailHero, HeroSkeleton } from "../detail/DetailHero";
import { DetailBody, HeroIconButton, artUrl } from "../detail/parts";
import { ProfileAvatar, profileKind } from "../profiles";
import { ActivitySection } from "./ActivitySection";
import { DevicesSection } from "./DevicesSection";
import { PasswordDialog } from "./PasswordDialog";
import { joined, roleOf } from "./format";

/**
 * Your own page: picture, color and name, password, the devices you're signed in on, and what
 * you've played. A sub-profile sees only its own plays; the account's settings stay with the
 * main profile.
 */
export function MyProfilePage() {
  const qc = useQueryClient();
  const user = useAuthStore((s) => s.user);
  const setUser = useAuthStore((s) => s.setUser);
  const profiles = useProfiles().data;
  const activity = useMyActivity().data;
  const [open, setOpen] = useState<"edit" | "password" | null>(null);
  const activeId = profiles?.active_profile_id ?? null;
  const main = profiles !== undefined && activeId === null;
  const sessions = useMySessions();
  if (!user || !profiles) return <HeroSkeleton />;
  const active = profiles.profiles.find((p) => p.id === activeId) ?? null;
  const picture = active ? null : artUrl(user.avatar_artifact_id);
  const close = () => setOpen(null);

  return (
    <DetailFrame accentFrom={picture} color={active ? null : user.color} testid="my-profile-page">
      <DetailHero
        kicker={active ? profileKind(active, "Profile") : roleOf(user)}
        title={active?.name ?? user.display_name}
        cover={picture}
        coverShape="circle"
        placeholder={
          <ProfileAvatar name={active?.name ?? user.display_name} kids={active?.is_kids} color={active ? null : user.color} className="size-full text-7xl" />
        }
        meta={active ? [user.display_name] : [`@${user.username}`, joined(user.created_at)]}
        actions={
          main && (
            <>
              <HeroIconButton icon={Pencil} label="Edit" onClick={() => setOpen("edit")} testid="my-profile-edit" />
              <HeroIconButton icon={KeyRound} label="Change password" onClick={() => setOpen("password")} testid="my-profile-password" />
            </>
          )
        }
      />
      <DetailBody>
        <ActivitySection activity={activity} title={active ? "Your activity" : "Activity"} />
        {main && (
          <DevicesSection
            sessions={sessions.data}
            onRevoke={async (s) => {
              await prismClient.revokeMySession(s.id);
              await qc.invalidateQueries({ queryKey: queryKeys.mySessions() });
            }}
          />
        )}
      </DetailBody>

      {open === "edit" && (
        <AppearanceDialog
          title="Edit profile"
          nameLabel="Display name"
          initial={{ name: user.display_name, picture: user.avatar_artifact_id ?? null, color: user.color ?? null }}
          preview={(p) => <ProfileAvatar name={p.name} src={p.src} color={p.color} size="xl" />}
          onSave={async (next) => {
            setUser(await prismClient.updateMe({ display_name: next.name, avatar_artifact_id: next.picture, color: next.color }));
          }}
          onClose={close}
        />
      )}
      {open === "password" && (
        <PasswordDialog
          mode="change"
          save={async (current, next) => {
            await prismClient.changePassword({ current_password: current, new_password: next });
            await qc.invalidateQueries({ queryKey: queryKeys.mySessions() });
            toast("Password changed");
          }}
          onClose={close}
        />
      )}
    </DetailFrame>
  );
}
