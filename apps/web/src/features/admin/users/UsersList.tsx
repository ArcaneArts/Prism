import { UserRound, Users } from "lucide-react";
import type { LibraryDto, UserDto } from "@prism/api-client";
import { Badge, Button, EmptyState, List, ListRow, errorText, toast } from "@prism/ui";
import { useUsers } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";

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

export function UsersList({ libs }: { libs?: LibraryDto[] }) {
  const users = useUsers().data;
  if (!users) return null;
  if (users.length === 0) return <EmptyState icon={Users} title="No users" />;
  return (
    <List title="Users">
      {users.map((u) => (
        <ListRow
          key={u.id}
          icon={UserRound}
          title={
            <>
              {u.display_name}
              <Badge variant={u.is_admin ? "default" : "secondary"}>{u.is_owner ? "Owner" : u.is_admin ? "Admin" : "Member"}</Badge>
              {u.is_disabled && <Badge variant="warning">Disabled</Badge>}
            </>
          }
          detail={`@${u.username}`}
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
