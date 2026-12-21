import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { TranscodeSettingsDto } from "@prism/api-client";
import { Button, Dialog, Field, Input, List, ListRow, Select, toast } from "@prism/ui";
import { queryKeys, useTranscodeSettings } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

function summary(settings: TranscodeSettingsDto) {
  const limit = settings.max_concurrent_transcodes;
  return `${limit} ${limit === 1 ? "slot" : "slots"} · ${settings.hls_segment_duration_secs}s segments · ${settings.idle_timeout_minutes} min idle`;
}

export function TranscodeSettings() {
  const query = useTranscodeSettings();
  const [editing, setEditing] = useState<TranscodeSettingsDto | null>(null);
  const settings = query.data;
  return (
    <List title="Playback">
      <ListRow
        title="Transcoding"
        detail={query.isError ? "Couldn’t load playback settings" : settings ? <span className="whitespace-normal">{summary(settings)}</span> : "Loading…"}
        data-testid="transcode-row"
        trailing={query.isError ? (
          <Button size="sm" variant="outline" disabled={query.isFetching} onClick={() => void query.refetch()}>
            Try again
          </Button>
        ) : (
          <Button
            size="sm"
            variant="outline"
            disabled={!settings}
            onClick={() => setEditing(settings ?? null)}
            aria-label="Configure transcoding"
            data-testid="admin-edit-transcode"
          >
            Configure
          </Button>
        )}
      />
      {editing && <TranscodeDialog initial={editing} onClose={() => setEditing(null)} />}
    </List>
  );
}

function TranscodeDialog({ initial, onClose }: { initial: TranscodeSettingsDto; onClose: () => void }) {
  const cache = useQueryClient();
  const [limit, setLimit] = useState(String(initial.max_concurrent_transcodes));
  const [seconds, setSeconds] = useState(initial.hls_segment_duration_secs);
  const [idleMinutes, setIdleMinutes] = useState(String(initial.idle_timeout_minutes));
  const { busy, error, submit } = useSubmit(async (action: "save" | "reset") => {
    const saved = action === "reset"
      ? await prismClient.resetTranscodeSettings()
      : await prismClient.updateTranscodeSettings({
          max_concurrent_transcodes: Number(limit),
          hls_segment_duration_secs: seconds,
          idle_timeout_minutes: Number(idleMinutes),
        });
    cache.setQueryData(queryKeys.admin.transcode(), saved);
    toast(`New streams: ${summary(saved)}`);
    onClose();
  });
  const close = () => { if (!busy) onClose(); };
  return (
    <Dialog
      open
      title="Transcoding"
      onClose={close}
      onSubmit={() => void submit("save")}
      error={error}
      data-testid="transcode-dialog"
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" className="mr-auto" disabled={busy} onClick={() => void submit("reset")}>
            Reset defaults
          </Button>
          <DialogFooter onClose={close} busy={busy} label="Save" testid="transcode-save" />
        </>
      }
    >
      <p className="text-sm text-muted-foreground">Changes apply to new streams and casts. Direct play has no conversion limit.</p>
      <Field label="Simultaneous conversions" hint="Choose 1 to 32. Each remux or encode uses one slot until it finishes. The default is 2.">
        <Input
          type="number"
          inputMode="numeric"
          min={1}
          max={32}
          step={1}
          required
          disabled={busy}
          value={limit}
          onChange={(event) => setLimit(event.target.value)}
          data-testid="transcode-limit"
        />
      </Field>
      <Field label="HLS segment length" hint="Shorter segments can start sooner but need more requests. Copied video follows the original keyframes.">
        <Select value={seconds} disabled={busy} onChange={(event) => setSeconds(Number(event.target.value))} data-testid="transcode-seconds">
          {[2, 3, 4, 5, 6, 7, 8].map((duration) => (
            <option key={duration} value={duration}>{duration} seconds{duration === 4 ? " (default)" : ""}</option>
          ))}
        </Select>
      </Field>
      <Field label="Idle timeout (minutes)" hint="After 1 to 120 minutes without a playlist or segment read, Prism removes temporary files, even when paused. The default is 15.">
        <Input
          type="number"
          inputMode="numeric"
          min={1}
          max={120}
          step={1}
          required
          disabled={busy}
          value={idleMinutes}
          onChange={(event) => setIdleMinutes(event.target.value)}
          data-testid="transcode-idle"
        />
      </Field>
    </Dialog>
  );
}
