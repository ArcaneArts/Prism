import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Pencil, UserRound } from "lucide-react";
import { EmptyState, Skeleton } from "@prism/ui";
import { AppearanceDialog } from "../../../components/AppearanceDialog";
import { queryKeys, useUsers } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { DetailFrame, DetailHero } from "../../detail/DetailHero";
import { HeroIconButton, artUrl } from "../../detail/parts";
import { ProfileAvatar } from "../../profiles";
import { roleOf } from "./UsersList";

const joined = (iso: string) => `Joined ${new Date(iso).toLocaleDateString(undefined, { month: "long", year: "numeric" })}`;

/** A user's page, in their color (chosen, else their picture's, else the app's violet). */
export function UserPage({ id }: { id: string }) {
  const qc = useQueryClient();
  const users = useUsers().data;
  const me = useAuthStore((s) => s.user);
  const setUser = useAuthStore((s) => s.setUser);
  const [editing, setEditing] = useState(false);
  const user = users?.find((u) => u.id === id);
  if (!users) return <Skeleton className="m-10 h-64" />;
  if (!user) return <EmptyState icon={UserRound} title="This user is gone" />;
  const picture = artUrl(user.avatar_artifact_id);

  return (
    <DetailFrame accentFrom={picture} color={user.color} testid="user-page">
      <DetailHero
        kicker={roleOf(user)}
        title={user.display_name}
        cover={picture}
        coverShape="circle"
        placeholder={<ProfileAvatar name={user.display_name} color={user.color} className="size-full text-7xl" />}
        meta={[`@${user.username}`, joined(user.created_at), user.is_disabled && "Disabled"]}
        actions={<HeroIconButton icon={Pencil} label="Edit" onClick={() => setEditing(true)} testid="user-edit" />}
      />
      {editing && (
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
            await qc.invalidateQueries({ queryKey: queryKeys.admin.users() });
          }}
          onClose={() => setEditing(false)}
        />
      )}
    </DetailFrame>
  );
}
