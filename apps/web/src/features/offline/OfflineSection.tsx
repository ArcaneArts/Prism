import { useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { OfflinePlanFileDto, OfflineRuleDto } from "@prism/api-client";
import {
  BatteryCharging,
  BookOpen,
  Download,
  Film,
  Headphones,
  Laptop,
  Monitor,
  Music,
  Pencil,
  Plus,
  Podcast,
  RefreshCw,
  Smartphone,
  Trash2,
  Tv,
  Wifi,
} from "lucide-react";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  List,
  ListRow,
  PageActions,
  ProgressBar,
  Skeleton,
  Switch,
  cn,
  errorText,
  toast,
} from "@prism/ui";
import { ago, count } from "../account/format";
import { formatBytes } from "../../lib/format";
import { queryKeys, useOfflineDevices, useOfflinePlan, useProfiles } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { DownloadList, useDownloads, type OpenDownload } from "./Downloads";
import { DeviceDialog, RemoveDeviceDialog, RuleDialog } from "./OfflineDialogs";
import { describeRule, localDeviceDefaults, localDeviceId, ruleIcon, useBackgroundSync, useSyncNow } from "./offline";

function platformIcon(platform: string) {
  switch (platform.toLowerCase()) {
    case "desktop":
      return Laptop;
    case "ios":
    case "android":
      return Smartphone;
    case "tv":
      return Tv;
    default:
      return Monitor;
  }
}

function itemIcon(kind: OfflinePlanFileDto["item_kind"]) {
  switch (kind) {
    case "movie":
    case "episode":
    case "series":
    case "season":
    case "extra":
    case "unclassified_video":
      return Film;
    case "audiobook":
      return Headphones;
    case "podcast_episode":
    case "podcast_show":
      return Podcast;
    case "ebook":
      return BookOpen;
    default:
      return Music;
  }
}

function skipLabel(reason: string): string {
  if (reason === "budget") return "Over space limit";
  if (reason === "restricted") return "Blocked by profile limit";
  if (reason === "no_file") return "No playable file";
  return reason;
}

/** The background switch's second line: off, the last run, or why the system won't schedule it. */
function backgroundDetail(b: ReturnType<typeof useBackgroundSync>): string {
  if (!b.enabled) return "Keeps this device's files current without opening Prism";
  if (b.scheduleError) return `The system won't schedule it: ${b.scheduleError}`;
  const last = b.last;
  if (!last) return "Runs every few hours";
  const when = ago(new Date(last.finishedAt).toISOString());
  if (last.stoppedReason === "waiting for Wi-Fi") return `Waiting for Wi-Fi (checked ${when})`;
  if (last.stoppedReason === "not signed in") return "Waiting for this device's sync session";
  if (last.stoppedReason) return `Last run stopped early, ${when}`;
  if (last.failed.length > 0) return `Last run ${when}: ${count(last.failed.length, "file")} didn't download`;
  return `Last synced ${when}`;
}

/** Per-device offline rules, synced space, and the server's evaluated download plan. */
export function OfflineSection(open: OpenDownload) {
  const qc = useQueryClient();
  const downloads = useDownloads().data ?? [];
  const thisId = useMemo(() => localDeviceId(), []);
  const devicesQuery = useOfflineDevices();
  const devices = devicesQuery.data?.devices ?? [];
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [registering, setRegistering] = useState(false);
  const [ruleModal, setRuleModal] = useState<"add" | OfflineRuleDto | null>(null);
  const [editingDevice, setEditingDevice] = useState(false);
  const [removingDevice, setRemovingDevice] = useState(false);

  const activeId =
    (selectedId && devices.some((d) => d.device_id === selectedId) ? selectedId : null) ??
    (devices.some((d) => d.device_id === thisId) ? thisId : null) ??
    devices[0]?.device_id ??
    null;
  const device = devices.find((d) => d.device_id === activeId) ?? null;
  const thisRegistered = devices.some((d) => d.device_id === thisId);
  const plan = useOfflinePlan(device?.device_id ?? null).data;
  const profile = useProfiles();
  const ownDevice = profile.isSuccess && (profile.data.active_profile_id ?? null) === (device?.profile_id ?? null);
  const localSyncId = ownDevice && device?.device_id === thisId ? thisId : null;
  const background = useBackgroundSync(localSyncId);
  const sync = useSyncNow(localSyncId, () => void background.refresh());

  const refresh = (deviceId: string) => {
    void qc.invalidateQueries({ queryKey: queryKeys.offlineDevices() });
    void qc.invalidateQueries({ queryKey: queryKeys.offlinePlan(deviceId) });
  };

  const registerThis = async () => {
    setRegistering(true);
    try {
      await prismClient.upsertOfflineDevice(thisId, { ...localDeviceDefaults(), budget_bytes: null });
      setSelectedId(thisId);
      refresh(thisId);
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setRegistering(false);
    }
  };

  const toggleRule = async (r: OfflineRuleDto, enabled: boolean) => {
    if (!device) return;
    try {
      await prismClient.updateOfflineRule(device.device_id, r.id, {
        kind: r.kind,
        target_id: r.target_id,
        item_count: r.item_count,
        enabled,
      });
      refresh(device.device_id);
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  const removeRule = async (r: OfflineRuleDto) => {
    if (!device) return;
    try {
      await prismClient.deleteOfflineRule(device.device_id, r.id);
      refresh(device.device_id);
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  if (!devicesQuery.data) {
    return (
      <div className="space-y-8" data-testid="settings-offline">
        {devicesQuery.isError ? <DownloadList title="On this device" downloads={downloads} {...open} /> : (
          <div className="space-y-4">
            <Skeleton className="h-28" />
            <Skeleton className="h-16" />
          </div>
        )}
      </div>
    );
  }

  if (!device) {
    return (
      <div data-testid="settings-offline">
        <EmptyState
          icon={Download}
          title="No offline rules yet"
          testid="offline-empty"
          action={
            <Button size="sm" onClick={() => void registerThis()} disabled={registering} data-testid="offline-register-this">
              Set up this device
            </Button>
          }
        >
          Pick shows, podcasts, playlists or bookshelves for each device to keep downloaded.
        </EmptyState>
      </div>
    );
  }

  const DevIcon = platformIcon(device.platform);
  const isThis = device.device_id === thisId;
  const restricted = plan?.skipped.filter((s) => s.reason === "restricted").length ?? 0;

  return (
    <div className="space-y-8" data-testid="settings-offline">
      {!thisRegistered && (
        <PageActions>
          <Button size="sm" variant="outline" onClick={() => void registerThis()} disabled={registering} data-testid="offline-register-this">
            <Plus className="size-4" />
            Set up this device
          </Button>
        </PageActions>
      )}

      {devices.length > 1 && (
        <List title="Devices">
          {devices.map((d) => (
            <ListRow
              key={d.device_id}
              icon={platformIcon(d.platform)}
              active={d.device_id === device.device_id}
              onClick={() => setSelectedId(d.device_id)}
              data-testid={`offline-device-row-${d.device_id}`}
              title={
                <>
                  <span className="truncate">{d.device_name}</span>
                  {d.device_id === thisId && <Badge variant="secondary">This device</Badge>}
                </>
              }
              detail={`${count(d.rules.length, "rule")} · ${count(d.held_files, "file")} synced (${formatBytes(d.held_bytes)})`}
            />
          ))}
        </List>
      )}

      <Card className="space-y-3 p-4 sm:p-5" data-testid="offline-device-card">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 items-center gap-3">
            <div className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-950 text-tint-300">
              <DevIcon className="size-5" />
            </div>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 text-sm font-semibold">
                <span className="truncate" data-testid="offline-device-title">{device.device_name}</span>
                {isThis && <Badge variant="secondary">This device</Badge>}
              </div>
              <div className="text-xs text-muted-foreground" data-testid="offline-space-summary">
                {[
                  `${count(device.held_files, "file")} synced (${formatBytes(device.held_bytes)})`,
                  plan
                    ? `${count(plan.files.length, "file")} planned (${formatBytes(plan.total_bytes)}${device.budget_bytes ? ` of ${formatBytes(device.budget_bytes)}` : ""})`
                    : null,
                  device.reported_at ? `Updated ${ago(device.reported_at)}` : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </div>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {localSyncId && sync.available && (
              <Button size="sm" onClick={() => void sync.run()} disabled={sync.busy} data-testid="offline-sync-now">
                <RefreshCw className={cn("size-4", sync.busy && "animate-spin")} />
                {sync.busy ? "Syncing…" : "Sync now"}
              </Button>
            )}
            <Button size="sm" variant="ghost" onClick={() => setEditingDevice(true)} data-testid="offline-edit-device">
              <Pencil className="size-4" />
              Edit
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setRemovingDevice(true)} data-testid="offline-remove-device">
              <Trash2 className="size-4" />
              Remove
            </Button>
          </div>
        </div>

        {device.budget_bytes != null && device.budget_bytes > 0 && plan && (
          <ProgressBar value={plan.total_bytes / device.budget_bytes} data-testid="offline-budget-bar" />
        )}

        {sync.progress && <p className="text-xs text-muted-foreground">{sync.progress}</p>}
        {sync.error && <p className="text-xs text-danger" data-testid="offline-sync-error">{sync.error}</p>}
        {!sync.error && sync.warning && (
          <p className="text-xs text-warn" data-testid="offline-sync-warning">{sync.warning}</p>
        )}
        {isThis && profile.isSuccess && !ownDevice && (
          <p className="text-xs text-muted-foreground" data-testid="offline-other-profile">
            Switch to the profile that registered this device to sync its files.
          </p>
        )}
        {localSyncId && !sync.available && (
          <p className="text-xs text-muted-foreground">
            Browsers edit rules here. Desktop and mobile apps store the downloaded files.
          </p>
        )}
      </Card>

      {isThis && downloads.length > 0 && <DownloadList title="On this device" downloads={downloads} {...open} />}

      {isThis && background.available && (
        <List title="Background sync" data-testid="offline-background">
          <ListRow
            icon={RefreshCw}
            title="Sync with the app closed"
            detail={backgroundDetail(background)}
            data-testid="offline-background-enabled"
            trailing={
              <Switch
                checked={background.enabled}
                disabled={background.saving}
                aria-label="Sync with the app closed"
                data-testid="offline-background-toggle"
                onChange={(e) => void background.update({ enabled: e.target.checked })}
              />
            }
          />
          {background.enabled && (
            <>
              <ListRow
                icon={Wifi}
                title="Only on Wi-Fi"
                detail={background.wifiOnly ? "Never uses mobile data" : "Also uses mobile data"}
                data-testid="offline-background-wifi"
                trailing={
                  <Switch
                    checked={background.wifiOnly}
                    disabled={background.saving}
                    aria-label="Only on Wi-Fi"
                    data-testid="offline-background-wifi-toggle"
                    onChange={(e) => void background.update({ wifiOnly: e.target.checked })}
                  />
                }
              />
              <ListRow
                icon={BatteryCharging}
                title="Only while charging"
                data-testid="offline-background-charging"
                trailing={
                  <Switch
                    checked={background.chargingOnly}
                    disabled={background.saving}
                    aria-label="Only while charging"
                    data-testid="offline-background-charging-toggle"
                    onChange={(e) => void background.update({ chargingOnly: e.target.checked })}
                  />
                }
              />
            </>
          )}
        </List>
      )}

      <List
        title="Rules"
        action={
          <Button size="sm" variant="ghost" onClick={() => setRuleModal("add")} data-testid="offline-add-rule">
            <Plus className="size-4" />
            Add rule
          </Button>
        }
      >
        {device.rules.length === 0 ? (
          <p className="px-3 py-2 text-sm text-muted-foreground" data-testid="offline-no-rules">
            No rules on this device yet.
          </p>
        ) : (
          device.rules.map((r, idx) => (
            <ListRow
              key={r.id}
              icon={ruleIcon(r.kind)}
              title={describeRule(r)}
              detail={!r.enabled ? "Paused" : r.target_unavailable ? "Sync resumes if access returns" : `Priority ${idx + 1}`}
              onClick={r.target_unavailable ? undefined : () => setRuleModal(r)}
              data-testid={`offline-rule-${r.id}`}
              trailing={
                <>
                  {!r.target_unavailable && (
                    <Switch
                      checked={r.enabled}
                      aria-label={`Enable ${describeRule(r)}`}
                      data-testid={`offline-rule-toggle-${r.id}`}
                      onChange={(event) => void toggleRule(r, event.target.checked)}
                    />
                  )}
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label={`Remove rule ${idx + 1}: ${describeRule(r)}`}
                    onClick={() => void removeRule(r)}
                    data-testid={`offline-rule-delete-${r.id}`}
                  >
                    Remove
                  </Button>
                </>
              }
            />
          ))
        )}
      </List>

      {plan && plan.files.length > 0 && (
        <List title="Planned files" data-testid="offline-plan-list">
          {plan.files.map((f) => (
            <ListRow
              key={f.media_file_id}
              icon={itemIcon(f.item_kind)}
              title={f.title}
              detail={[f.subtitle, formatBytes(f.size_bytes), f.encrypted && "Encrypted S3"].filter(Boolean).join(" · ")}
              data-testid={`offline-plan-file-${f.media_file_id}`}
            />
          ))}
        </List>
      )}

      {plan && plan.skipped.length > 0 && (
        <List title="Skipped" data-testid="offline-plan-skipped">
          {restricted > 0 && (
            <ListRow icon={Download} title={count(restricted, "item")} detail={skipLabel("restricted")} />
          )}
          {plan.skipped.map((s) => s.reason !== "restricted" && (
            <ListRow
              key={`${s.rule_id}-${s.item_id}`}
              icon={Download}
              title={s.title ?? "Unavailable item"}
              detail={skipLabel(s.reason)}
              data-testid={`offline-plan-skip-${s.item_id}`}
            />
          ))}
        </List>
      )}

      {ruleModal && (
        <RuleDialog
          device={device}
          ownDevice={ownDevice}
          rule={ruleModal === "add" ? undefined : ruleModal}
          onClose={() => setRuleModal(null)}
        />
      )}
      {editingDevice && <DeviceDialog device={device} onClose={() => setEditingDevice(false)} />}
      {removingDevice && <RemoveDeviceDialog device={device} onClose={() => setRemovingDevice(false)} />}
    </div>
  );
}
