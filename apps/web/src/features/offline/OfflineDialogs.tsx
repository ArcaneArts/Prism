import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { OfflineDeviceDto, OfflineRuleDto, OfflineRuleKind } from "@prism/api-client";
import { Button, Dialog, Field, Input, Select } from "@prism/ui";
import { queryKeys, useBookshelves, useListenItems, usePlaylists, useProfiles, useWatchHome } from "../../lib/queries";
import { prismClient } from "../../lib/store";
import { RULE_KINDS } from "./offline";

const GB = 1024 ** 3;

function useRefresh(deviceId: string) {
  const qc = useQueryClient();
  return () => {
    void qc.invalidateQueries({ queryKey: queryKeys.offlineDevices() });
    void qc.invalidateQueries({ queryKey: queryKeys.offlinePlan(deviceId) });
  };
}

/** Add a rule, or change one: what kind, which playlist / shelf / show, and how many. */
export function RuleDialog({ device, rule, onClose }: { device: OfflineDeviceDto; rule?: OfflineRuleDto; onClose: () => void }) {
  const refresh = useRefresh(device.device_id);
  const [kind, setKind] = useState<OfflineRuleKind>(rule?.kind ?? "next_episodes");
  const [target, setTarget] = useState<string>(rule?.target_id ?? "");
  const [count, setCount] = useState(String(rule?.item_count ?? 3));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const playlists = usePlaylists(kind === "playlist").data ?? [];
  const profile = useProfiles();
  const ownDevice = profile.isSuccess && (profile.data.active_profile_id ?? null) === (device.profile_id ?? null);
  const shelves = useBookshelves().data ?? [];
  const shows = useWatchHome(null).data?.recent_series ?? [];
  const books = useListenItems("audiobook", { libraryId: null, enabled: kind === "audiobook_in_progress" }).data ?? [];

  const choices: { id: string; name: string }[] =
    kind === "playlist"
      ? playlists.map((p) => ({ id: p.id, name: p.name }))
      : kind === "bookshelf"
        ? shelves.map((s) => ({ id: s.id, name: s.name }))
        : kind === "next_episodes"
          ? shows.map((s) => ({ id: s.id, name: s.title }))
          : kind === "audiobook_in_progress"
            ? books.map((b) => ({ id: b.id, name: b.title }))
            : [];
  const needsTarget = RULE_KINDS.find((k) => k.kind === kind)?.needsTarget ?? false;
  const anyLabel =
    kind === "next_episodes" ? "Every show you're watching" : kind === "audiobook_in_progress" ? "Whatever you're listening to" : "Every podcast you play";

  const save = async () => {
    const n = Number(count);
    if (!Number.isInteger(n) || n < 1 || n > 200) {
      setError("Pick a number from 1 to 200.");
      return;
    }
    if (needsTarget && !target) {
      setError(kind === "playlist" ? "Pick a playlist." : "Pick a bookshelf.");
      return;
    }
    setBusy(true);
    setError(null);
    const req = { kind, target_id: target || null, item_count: n, enabled: rule?.enabled ?? true };
    try {
      if (rule) await prismClient.updateOfflineRule(device.device_id, rule.id, req);
      else await prismClient.createOfflineRule(device.device_id, req);
      refresh();
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Couldn't save the rule");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={rule ? "Edit rule" : "Add rule"}
      onSubmit={() => void save()}
      error={error}
      data-testid="offline-rule-dialog"
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy} data-testid="offline-rule-save">
            {rule ? "Save" : "Add"}
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <Field label="Keep">
          <Select
            value={kind}
            onChange={(e) => {
              setKind(e.target.value as OfflineRuleKind);
              setTarget("");
            }}
            data-testid="offline-rule-kind"
          >
            {RULE_KINDS.filter((k) => k.kind !== "bookshelf" || ownDevice).map((k) => (
              <option key={k.kind} value={k.kind}>
                {k.label}
              </option>
            ))}
          </Select>
        </Field>
        {(needsTarget || choices.length > 0) && (
          <Field label={kind === "playlist" ? "Playlist" : kind === "bookshelf" ? "Bookshelf" : kind === "next_episodes" ? "Show" : "Audiobook"}>
            <Select value={target} onChange={(e) => setTarget(e.target.value)} data-testid="offline-rule-target">
              <option value="">{needsTarget ? "Choose…" : anyLabel}</option>
              {choices.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
          </Field>
        )}
        <Field label={kind === "next_episodes" || kind === "podcast_latest" ? "Episodes each" : "At most"}>
          <Input type="number" min={1} max={200} value={count} onChange={(e) => setCount(e.target.value)} data-testid="offline-rule-count" />
        </Field>
      </div>
    </Dialog>
  );
}

/** Rename a device and set how much space it may use. */
export function DeviceDialog({ device, onClose }: { device: OfflineDeviceDto; onClose: () => void }) {
  const refresh = useRefresh(device.device_id);
  const [name, setName] = useState(device.device_name);
  const [budget, setBudget] = useState(device.budget_bytes ? String(Math.round((device.budget_bytes / GB) * 10) / 10) : "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const save = async () => {
    const gb = budget.trim() === "" ? null : Number(budget);
    if (gb !== null && (!Number.isFinite(gb) || gb <= 0)) {
      setError("Space must be a number of GB above 0, or empty for no limit.");
      return;
    }
    setBusy(true);
    try {
      await prismClient.upsertOfflineDevice(device.device_id, {
        device_name: name.trim() || device.device_name,
        platform: device.platform,
        budget_bytes: gb === null ? null : Math.round(gb * GB),
      });
      refresh();
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Couldn't save");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Edit device"
      onSubmit={() => void save()}
      error={error}
      data-testid="offline-device-dialog"
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy} data-testid="offline-device-save">
            Save
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <Field label="Name">
          <Input value={name} onChange={(e) => setName(e.target.value)} data-testid="offline-device-name" />
        </Field>
        <Field label="Space for offline files (GB)" hint="Leave empty for no limit. Files past the limit wait until there's room.">
          <Input inputMode="decimal" value={budget} placeholder="No limit" onChange={(e) => setBudget(e.target.value)} data-testid="offline-device-budget" />
        </Field>
      </div>
    </Dialog>
  );
}

/** Confirm removing a device and its rules. */
export function RemoveDeviceDialog({ device, onClose }: { device: OfflineDeviceDto; onClose: () => void }) {
  const refresh = useRefresh(device.device_id);
  const [busy, setBusy] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Remove ${device.device_name}?`}
      data-testid="offline-remove-dialog"
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={busy}
            data-testid="offline-remove-confirm"
            onClick={async () => {
              setBusy(true);
              await prismClient.deleteOfflineDevice(device.device_id).finally(() => setBusy(false));
              refresh();
              onClose();
            }}
          >
            Remove
          </Button>
        </>
      }
    >
      <p className="text-sm text-muted-foreground">Its rules go too. Files already on it stay until it syncs again.</p>
    </Dialog>
  );
}
