import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { TranscodeSettingsDto } from "@prism/api-client";
import { Button, Dialog, Field, Input, List, ListRow, Select, toast } from "@prism/ui";
import { queryKeys, useTranscodeSettings } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

const encoders = [
  { value: "auto", label: "Automatic" },
  { value: "software", label: "Software only" },
  { value: "prefer_videotoolbox", label: "Apple VideoToolbox" },
  { value: "prefer_nvenc", label: "NVIDIA NVENC" },
  { value: "prefer_qsv", label: "Intel Quick Sync" },
  { value: "prefer_vaapi", label: "VAAPI" },
  { value: "prefer_amf", label: "AMD AMF" },
] satisfies { value: TranscodeSettingsDto["hw_accel_preference"]; label: string }[];

function encoderChoice(value: string) {
  return encoders.find((choice) => choice.value === value);
}

function summary(settings: TranscodeSettingsDto) {
  const limit = settings.max_concurrent_transcodes;
  const parts = [`${limit} ${limit === 1 ? "slot" : "slots"}`, `${settings.hls_segment_duration_secs}s segments`];
  if (settings.idle_timeout_minutes != null) parts.push(`${settings.idle_timeout_minutes}\u00a0min idle`);
  if (settings.temp_cache_max_mb != null) parts.push(`${settings.temp_cache_max_mb}\u00a0MiB cache`);
  if (settings.max_output_mib > 0) parts.push(`${settings.max_output_mib}\u00a0MiB per conversion`);
  const encoder = encoderChoice(settings.hw_accel_preference);
  if (encoder) parts.push(`H.264: ${encoder.label}`);
  return parts.join(" · ");
}

export function TranscodeSettings() {
  const query = useTranscodeSettings();
  const [editing, setEditing] = useState<TranscodeSettingsDto | null>(null);
  const settings = query.data;
  return (
    <List title="Playback">
      <ListRow
        title="Transcoding"
        detail={query.isError ? "Couldn’t load playback settings" : settings ? <span className="block whitespace-normal text-balance">{summary(settings)}</span> : "Loading…"}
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
  const [idleMinutes, setIdleMinutes] = useState(initial.idle_timeout_minutes?.toString());
  const [cacheMiB, setCacheMiB] = useState(initial.temp_cache_max_mb?.toString());
  const [outputMiB, setOutputMiB] = useState(initial.max_output_mib ? String(initial.max_output_mib) : "");
  const preferences = initial.encoder_preferences ?? ["auto", "software"];
  const [encoder, setEncoder] = useState(encoderChoice(initial.hw_accel_preference));
  const { busy, error, submit } = useSubmit(async (action: "save" | "reset") => {
    const saved = action === "reset"
      ? await prismClient.resetTranscodeSettings()
      : await prismClient.updateTranscodeSettings({
          max_concurrent_transcodes: Number(limit),
          hls_segment_duration_secs: seconds,
          idle_timeout_minutes: idleMinutes == null ? undefined : Number(idleMinutes),
          temp_cache_max_mb: cacheMiB == null ? undefined : Number(cacheMiB),
          max_output_mib: initial.max_output_mib == null ? undefined : Number(outputMiB),
          hw_accel_preference: encoder?.value,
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
      bodyClassName="space-y-3 sm:max-h-none"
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
      <p className="text-sm text-muted-foreground">Changes take effect on the next conversion. Direct play is unaffected.</p>
      <Field label="Simultaneous conversions" hint="Each conversion uses one slot until it finishes. Choose 1 to 32. Default: 2.">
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
      {idleMinutes != null && <Field label="Idle timeout (minutes)" hint="Remove files after 1 to 120 minutes without a read, even when paused. Default: 15.">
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
      </Field>}
      {cacheMiB != null && <Field label="Replay cache (MiB)" hint="Over budget, Prism removes finished streams after a minute without a read, oldest first. Default: 4096.">
        <Input
          type="number"
          inputMode="numeric"
          min={1}
          max={1048576}
          step={1}
          required
          disabled={busy}
          value={cacheMiB}
          onChange={(event) => setCacheMiB(event.target.value)}
          data-testid="transcode-cache"
        />
      </Field>}
      {initial.max_output_mib != null && <Field label="Output per conversion (MiB)" hint="Prism stops playback if all qualities combined exceed this size. Leave blank for no limit.">
        <Input
          type="number"
          inputMode="numeric"
          min={1}
          max={1048576}
          step={1}
          placeholder="No limit"
          disabled={busy}
          value={outputMiB}
          onChange={(event) => setOutputMiB(event.target.value)}
        />
      </Field>}
      {encoder && <Field label="H.264 encoder" hint="Automatic tries hardware on a Mac. Prism uses software for bitrate limits or if the chosen encoder can’t start.">
        <Select value={encoder.value} disabled={busy} onChange={(event) => setEncoder(encoderChoice(event.target.value))}>
          {encoders.filter(({ value }) => preferences.includes(value)).map(({ value, label }) => (
            <option key={value} value={value}>{label}{value === "auto" ? " (default)" : ""}</option>
          ))}
        </Select>
      </Field>}
    </Dialog>
  );
}
