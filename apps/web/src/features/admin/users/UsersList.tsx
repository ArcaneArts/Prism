import { Users } from "lucide-react";
import type { LibraryDto, UserDto } from "@prism/api-client";
import { Badge, Button, EmptyState, List, ListRow, errorText, toast } from "@prism/ui";
import { openUser } from "../../../lib/detailStore";
import { useUsers } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { artUrl } from "../../detail/parts";
import { ProfileAvatar } from "../../profiles";

async function grantReadAll(user: UserDto, libs: LibraryDto[]) {
  try {
    await prismClient.setUserPermissions(user.id, {
      permissions: libs.map((l) => ({ library_id: l.id, access_level: "read", can_delete: false, can_download: true })),
    });
    toast(`${user.display_name} can read all libraries`);
  } catch (err) {
    toast(errorText(err), "error");
  }
}

export const roleOf = (u: UserDto) => (u.is_owner ? "Owner" : u.is_admin ? "Admin" : "Member");

/** The server's users; each row opens the user's page. */
export function UsersList({ libs }: { libs?: LibraryDto[] }) {
  const users = useUsers().data;
  if (!users) return null;
  if (users.length === 0) return <EmptyState icon={Users} title="No users" />;
  return (
    <List title="Users">
      {users.map((u) => (
        <ListRow
          key={u.id}
          leading={<ProfileAvatar name={u.display_name} src={artUrl(u.avatar_artifact_id)} color={u.color} size="lg" />}
          title={
            <>
              {u.display_name}
              <Badge variant={u.is_admin ? "default" : "secondary"}>{roleOf(u)}</Badge>
              {u.is_disabled && <Badge variant="warning">Disabled</Badge>}
            </>
          }
          detail={`@${u.username}`}
          onClick={() => openUser(u.id)}
          data-testid={`user-row-${u.username}`}
          trailing={
            !u.is_admin && libs && libs.length > 0 ? (
              <Button size="sm" variant="outline" onClick={() => void grantReadAll(u, libs)}>
                Grant read access
              </Button>
            ) : undefined
          }
        />
      ))}
    </List>
  );
}
