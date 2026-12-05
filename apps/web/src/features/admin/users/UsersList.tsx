import { Users } from "lucide-react";
import { Badge, EmptyState, List, ListRow, cn } from "@prism/ui";
import { openUser } from "../../../lib/detailStore";
import { useUsers } from "../../../lib/queries";
import { PresenceDot, PresenceLabel } from "../../account/Presence";
import { presenceOf, roleOf } from "../../account/format";
import { artUrl } from "../../detail/parts";
import { ProfileAvatar } from "../../profiles";

export { roleOf };

/**
 * The server's users: who they are, their role, and what they're up to (playing something, active
 * now, last seen or disabled). Each row opens the user's page.
 */
export function UsersList() {
  const users = useUsers().data;
  if (!users) return null;
  if (users.length === 0) return <EmptyState icon={Users} title="No users" />;
  return (
    <List title="Users" className="prism-stagger">
      {users.map((u) => {
        const tone = presenceOf(u).tone;
        return (
          <ListRow
            key={u.id}
            leading={
              <span className="relative shrink-0">
                <ProfileAvatar
                  name={u.display_name}
                  src={artUrl(u.avatar_artifact_id)}
                  color={u.color}
                  size="lg"
                  className={cn(u.is_disabled && "opacity-50 grayscale")}
                />
                {(tone === "playing" || tone === "active") && (
                  <PresenceDot tone={tone} className="absolute -bottom-0.5 -right-0.5 rounded-full ring-2 ring-background" />
                )}
              </span>
            }
            title={
              <>
                <span className="truncate">{u.display_name}</span>
                {(u.is_owner || u.is_admin) && <Badge variant="secondary">{roleOf(u)}</Badge>}
                {u.is_disabled && <Badge variant="warning">Disabled</Badge>}
              </>
            }
            detail={
              <span className="flex min-w-0 items-center gap-1.5">
                <span className="shrink-0">@{u.username}</span>
                {!u.is_disabled && (
                  <>
                    <span aria-hidden>·</span>
                    <PresenceLabel user={u} dot={false} />
                  </>
                )}
              </span>
            }
            onClick={() => openUser(u.id)}
            data-testid={`user-row-${u.username}`}
          />
        );
      })}
    </List>
  );
}
