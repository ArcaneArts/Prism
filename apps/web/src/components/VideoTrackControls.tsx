import type { AudioStreamDto, MediaFileDto } from "@prism/api-client";
import { AudioLines, Layers } from "lucide-react";
import { VideoTrackPicker } from "./VideoTrackPicker";

const languages = typeof Intl.DisplayNames === "function"
  ? new Intl.DisplayNames(undefined, { type: "language", fallback: "none" })
  : null;

function languageLabel(tag: string | null | undefined) {
  if (!tag || tag.toLowerCase() === "und") return null;
  try {
    return languages?.of(tag) ?? tag;
  } catch {
    return tag;
  }
}

export function audioLabels(tracks: readonly AudioStreamDto[]) {
  const labels = tracks.map((track, index) => {
    const language = languageLabel(track.language);
    const title = track.title?.toLowerCase() === language?.toLowerCase() ? null : track.title;
    const name = [language, title].filter(Boolean).join(" · ");
    const channels = track.channels === 1 ? "Mono" : track.channels === 2 ? "Stereo"
      : track.channels ? `${track.channels} ch` : null;
    return [name || `Track ${index + 1}`, track.codec?.toUpperCase(), channels].filter(Boolean).join(" · ");
  });
  return labels.map((label, index) => {
    const suffix = tracks[index]?.is_default ? " · Default" : "";
    return labels.indexOf(label) === labels.lastIndexOf(label)
      ? `${label}${suffix}` : `Track ${index + 1} · ${label}${suffix}`;
  });
}

interface VideoTrackControlsProps {
  versions: readonly MediaFileDto[];
  fileId: string | null;
  audioIndex: number | null;
  native: boolean;
  disabled: boolean;
  onSelect: (fileId: string, audioIndex: number | null) => void;
}

export function VideoTrackControls({ versions, fileId, audioIndex, native, disabled, onSelect }: VideoTrackControlsProps) {
  const tracks = native ? [] : versions.find((file) => file.id === fileId)?.audio_streams ?? [];
  const selected = audioIndex ?? tracks.find((track) => track.is_default)?.index;
  if (versions.length < 2 && tracks.length < 2) return null;
  const labels = audioLabels(tracks);
  return (
    <>
      {versions.length > 1 && (
        <VideoTrackPicker icon={Layers} aria-label="Version" value={fileId ?? ""}
          disabled={disabled} onChange={(event) => onSelect(event.target.value, null)} data-testid="version-select">
          {versions.map((file) => (
            <option key={file.id} value={file.id} data-testid={`version-option-${file.version_label ?? file.filename}`}>
              {file.version_label ?? file.filename}{file.height ? ` · ${file.height}p` : ""}
            </option>
          ))}
        </VideoTrackPicker>
      )}
      {fileId && tracks.length > 1 && (
        <VideoTrackPicker icon={AudioLines} aria-label="Audio track" value={selected}
          title={labels[tracks.findIndex((track) => track.index === selected)]}
          disabled={disabled} onChange={(event) => onSelect(fileId, Number(event.target.value))}>
          {tracks.map((track, index) => <option key={track.index} value={track.index}>{labels[index]}</option>)}
        </VideoTrackPicker>
      )}
    </>
  );
}
