import { useQueryClient } from "@tanstack/react-query";
import { Gauge, Library, ShieldCheck, Star, UserCheck } from "lucide-react";
import type { LibraryDto, UserDto, UserLibraryPermissionDto } from "@prism/api-client";
import { ArtworkImage, List, ListRow, Select, Skeleton, Switch, errorText, toast } from "@prism/ui";
import { queryKeys, useLibraries, useUserPermissions } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { DetailSection } from "../../detail/parts";
import { BITRATES, RATINGS } from "../../profiles/shared";
import { typeLabel, useLibraryLook } from "../libraries/look";

/**
 * Saves a change to the user and refreshes every view of them. The change shows at once and
 * rolls back if the server refuses it.
 */
function useSaveUser(user: UserDto) {
  const qc = useQueryClient();
  return async (patch: Parameters<typeof prismClient.updateUser>[1], done: string) => {
    const key = queryKeys.admin.user(user.id);
    const before = qc.getQueryData<UserDto>(key) ?? user;
    qc.setQueryData<UserDto>(key, { ...before, ...(patch as Partial<UserDto>) });
    try {
      const saved = await prismClient.updateUser(user.id, patch);
      qc.setQueryData(key, saved);
      await qc.invalidateQueries({ queryKey: queryKeys.admin.users() });
      toast(done);
    } catch (err) {
      qc.setQueryData(key, before);
      toast(errorText(err), "error");
    }
  };
}

/**
 * Role, whether they can sign in, and the limits on what they stream and see. The owner's role
 * and status are fixed, and you can't demote or disable yourself.
 */
export function AccessSection({ user }: { user: UserDto }) {
  const me = useAuthStore((s) => s.user);
  const save = useSaveUser(user);
  const locked = user.is_owner || user.id === me?.id;
  const self = "You can't change this for yourself";
  const bitrates = BITRATES.some((b) => b.value === (user.max_bitrate_bps ?? null))
    ? BITRATES
    : [...BITRATES, { label: `${Math.round((user.max_bitrate_bps ?? 0) / 1000)} kbps`, value: user.max_bitrate_bps ?? null }];

  return (
    <DetailSection title="Access" testid="user-access">
      <List>
        <ListRow
          icon={ShieldCheck}
          title="Admin"
          detail={user.is_owner ? "The owner is always an admin" : locked ? self : "Manages libraries, users and server settings"}
          trailing={
            <Switch
              aria-label="Admin"
              checked={user.is_admin || user.is_owner}
              disabled={locked}
              onChange={(e) =>
                void save({ is_admin: e.target.checked }, e.target.checked ? `${user.display_name} is an admin` : `${user.display_name} is a member`)
              }
              data-testid="user-admin-switch"
            />
          }
        />
        <ListRow
          icon={UserCheck}
          title="Can sign in"
          detail={user.is_owner ? "The owner can always sign in" : locked ? self : "Turning this off signs them out everywhere"}
          trailing={
            <Switch
              aria-label="Can sign in"
              checked={!user.is_disabled}
              disabled={locked}
              onChange={(e) =>
                void save({ is_disabled: !e.target.checked }, e.target.checked ? `${user.display_name} can sign in` : `${user.display_name} is disabled`)
              }
              data-testid="user-enabled-switch"
            />
          }
        />
        <ListRow
          icon={Gauge}
          title="Streaming quality"
          detail="Higher-bitrate video is converted down"
          trailing={
            <Select
              compact
              className="w-auto"
              aria-label="Streaming quality"
              value={user.max_bitrate_bps ?? ""}
              onChange={(e) => void save({ max_bitrate_bps: e.target.value ? Number(e.target.value) : null }, "Streaming quality saved")}
              data-testid="user-bitrate"
            >
              {bitrates.map((b) => (
                <option key={b.label} value={b.value ?? ""}>
                  {b.label}
                </option>
              ))}
            </Select>
          }
        />
        <ListRow
          icon={Star}
          title="Content ratings"
          detail="Titles rated above this are hidden"
          trailing={
            <Select
              compact
              className="w-auto"
              aria-label="Content ratings"
              value={user.content_rating_limit ?? ""}
              onChange={(e) => void save({ content_rating_limit: e.target.value || null }, "Content ratings saved")}
              data-testid="user-rating"
            >
              <option value="">Any</option>
              {RATINGS.map((r) => (
                <option key={r} value={r}>
                  Up to {r}
                </option>
              ))}
            </Select>
          }
        />
      </List>
    </DetailSection>
  );
}

type Level = "none" | "view" | "download" | "manage";

const LEVELS: { id: Level; label: string }[] = [
  { id: "none", label: "No access" },
  { id: "view", label: "Can view" },
  { id: "download", label: "Can download" },
  { id: "manage", label: "Can manage" },
];

function levelOf(p?: UserLibraryPermissionDto): Level {
  if (!p) return "none";
  if (p.access_level === "read_write") return "manage";
  return p.can_download ? "download" : "view";
}

function permissionFor(library_id: string, level: Exclude<Level, "none">): UserLibraryPermissionDto {
  return {
    library_id,
    access_level: level === "manage" ? "read_write" : "read",
    can_download: level !== "view",
    can_delete: level === "manage",
  };
}

function LibraryMark({ lib }: { lib: LibraryDto }) {
  const { image, color } = useLibraryLook(lib);
  return (
    <div className="grid size-10 shrink-0 place-items-center overflow-hidden rounded-lg" style={{ background: `color-mix(in oklab, ${color} 45%, #0a0a0d)` }}>
      {image ? <ArtworkImage src={image} alt="" className="size-full object-cover" /> : <Library className="size-[18px] text-white/85" />}
    </div>
  );
}

/** Which libraries a member can open, and what they can do there. Admins open them all. */
export function LibrariesSection({ user }: { user: UserDto }) {
  const qc = useQueryClient();
  const libs = useLibraries().data;
  const perms = useUserPermissions(user.id).data;
  const admin = user.is_admin || user.is_owner;

  const change = async (lib: LibraryDto, level: Level) => {
    const rest = (perms ?? []).filter((p) => p.library_id !== lib.id);
    const next = level === "none" ? rest : [...rest, permissionFor(lib.id, level)];
    const key = queryKeys.admin.userPart(user.id, "permissions");
    const before = perms;
    qc.setQueryData(key, next);
    try {
      await prismClient.setUserPermissions(user.id, { permissions: next });
      toast(level === "none" ? `${lib.name} hidden from ${user.display_name}` : `${user.display_name} ${LEVELS.find((l) => l.id === level)!.label.toLowerCase()} ${lib.name}`);
    } catch (err) {
      qc.setQueryData(key, before);
      toast(errorText(err), "error");
    }
  };

  return (
    <DetailSection title="Libraries" testid="user-libraries">
      {admin ? (
        <p className="text-sm text-muted-foreground">Admins can open every library.</p>
      ) : !libs || !perms ? (
        <Skeleton className="h-14" />
      ) : libs.length === 0 ? (
        <p className="text-sm text-muted-foreground">No libraries yet.</p>
      ) : (
        <List className="prism-stagger">
          {libs.map((lib) => {
            const level = levelOf(perms.find((p) => p.library_id === lib.id));
            return (
              <ListRow
                key={lib.id}
                leading={<LibraryMark lib={lib} />}
                title={lib.name}
                detail={typeLabel(lib)}
                data-testid={`user-library-${lib.name}`}
                trailing={
                  <Select
                    compact
                    className="w-auto"
                    aria-label={`Access to ${lib.name}`}
                    value={level}
                    onChange={(e) => void change(lib, e.target.value as Level)}
                    data-testid={`user-library-access-${lib.name}`}
                  >
                    {LEVELS.map((l) => (
                      <option key={l.id} value={l.id}>
                        {l.label}
                      </option>
                    ))}
                  </Select>
                }
              />
            );
          })}
        </List>
      )}
    </DetailSection>
  );
}
