import { useState } from "react";
import { Laptop, LogOut, Monitor, Smartphone, Tv } from "lucide-react";
import type { SessionDto } from "@prism/api-client";
import { Badge, Button, List, ListRow, Skeleton, errorText, toast } from "@prism/ui";
import { DetailSection } from "../detail/parts";
import { ago } from "./format";

const PLATFORMS: Record<string, { label: string; icon: typeof Monitor }> = {
  web: { label: "Browser", icon: Monitor },
  desktop: { label: "Desktop app", icon: Laptop },
  ios: { label: "iPhone or iPad", icon: Smartphone },
  android: { label: "Android", icon: Smartphone },
  tv: { label: "TV", icon: Tv },
};

const platformOf = (p: string) => PLATFORMS[p.toLowerCase()] ?? { label: p, icon: Monitor };

/**
 * Signed-in devices, most recently used first, each with a sign-out. "Sign out everywhere"
 * keeps the device you're using.
 */
export function DevicesSection({
  sessions,
  onRevoke,
  onRevokeAll,
}: {
  sessions?: SessionDto[];
  onRevoke: (s: SessionDto) => Promise<unknown>;
  onRevokeAll?: () => Promise<unknown>;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const run = async (key: string, f: () => Promise<unknown>, done: string) => {
    setBusy(key);
    try {
      await f();
      toast(done);
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(null);
    }
  };
  const others = (sessions ?? []).filter((s) => !s.current);

  return (
    <DetailSection
      title="Devices"
      testid="devices"
      action={
        onRevokeAll &&
        others.length > 1 && (
          <Button
            size="sm"
            variant="ghost"
            disabled={busy !== null}
            onClick={() => void run("all", onRevokeAll, "Signed out everywhere")}
            data-testid="devices-sign-out-all"
          >
            <LogOut className="size-4" /> Sign out everywhere
          </Button>
        )
      }
    >
      {!sessions ? (
        <Skeleton className="h-14" />
      ) : sessions.length === 0 ? (
        <p className="text-sm text-muted-foreground">Not signed in anywhere.</p>
      ) : (
        <List className="prism-stagger">
          {sessions.map((s) => {
            const p = platformOf(s.platform);
            return (
              <ListRow
                key={s.id}
                icon={p.icon}
                title={
                  <>
                    <span className="truncate">{s.device_name}</span>
                    {s.current && <Badge variant="secondary">This device</Badge>}
                  </>
                }
                detail={[p.label, s.profile_name && `as ${s.profile_name}`, s.ip_addr, s.current ? "Now" : `Seen ${ago(s.last_seen_at)}`]
                  .filter(Boolean)
                  .join(" · ")}
                data-testid={`device-${s.device_id}`}
                trailing={
                  !s.current && (
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busy !== null}
                      onClick={() => void run(s.id, () => onRevoke(s), `Signed out ${s.device_name}`)}
                      data-testid={`device-sign-out-${s.device_id}`}
                    >
                      Sign out
                    </Button>
                  )
                }
              />
            );
          })}
        </List>
      )}
    </DetailSection>
  );
}
