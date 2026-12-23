import type { SubtitleTrackDto } from "@prism/api-client";
import { mediaStartMs, type PlayerTrack } from "@prism/player";
import { prismClient } from "./store";

function browserTrack(track: SubtitleTrackDto) {
  return track.format === "srt" || track.format === "vtt";
}

function baseLanguage(tag: string) {
  try {
    return new Intl.Locale(tag.replaceAll("_", "-")).language;
  } catch {
    return tag.toLowerCase();
  }
}

export function embeddedSubtitle(tracks: readonly PlayerTrack[], language: string) {
  const wanted = baseLanguage(language);
  const matches = tracks.filter(track => track.trackType === "sub" && !track.sidecarId && track.lang &&
    baseLanguage(track.lang) === wanted);
  return matches.find(track => track.selected) ?? matches[0];
}

// undefined lets the player choose its default. null explicitly disables subtitles.
export function preferredSidecar(
  tracks: readonly SubtitleTrackDto[],
  language: string | null | undefined,
  native: boolean,
): string | null | undefined {
  if (!language) return undefined;
  if (language === "off") return null;
  const wanted = baseLanguage(language);
  const matches = tracks.filter(track => track.language && baseLanguage(track.language) === wanted &&
    (native || browserTrack(track)));
  const full = matches.filter(track => !track.is_forced);
  const choices = full.length ? full : matches;
  return (choices.find(track => track.is_default) ?? choices[0])?.id;
}

export function selectedSidecar(video: HTMLVideoElement | null, fallback?: string | null) {
  const tracks = video && activeSidecars.get(video);
  if (!tracks?.length) return fallback;
  return tracks.find(({ node }) => node.track.mode === "showing")?.id ?? null;
}

type Sidecar = { node: HTMLTrackElement; id: string; loading?: boolean; source?: string };
const activeSidecars = new WeakMap<HTMLVideoElement, Sidecar[]>();

function alignCues(track: TextTrack, startMs: number) {
  const offset = startMs / 1000;
  for (const cue of Array.from(track.cues ?? [])) {
    if (cue.endTime <= offset) {
      track.removeCue(cue);
    } else {
      cue.startTime = Math.max(0, cue.startTime - offset);
      cue.endTime -= offset;
    }
  }
}

export function attachVideoSubtitles(video: HTMLVideoElement, subtitles: readonly SubtitleTrackDto[], options: {
  onError: (message: string) => void;
  onSelection: (language: string | null | undefined) => void;
  selectedId?: string | null;
  signal: AbortSignal;
}) {
  const { onError, selectedId, signal } = options;
  if (signal.aborted) return;
  const startMs = mediaStartMs(video);
  const tracks: Sidecar[] = [];
  for (const subtitle of subtitles) {
    if (!browserTrack(subtitle)) continue;
    const node = document.createElement("track");
    node.kind = "subtitles";
    node.label = subtitle.label;
    node.srclang = subtitle.language ?? "en";
    node.default = selectedId === undefined && subtitle.is_default;
    if (startMs > 0) node.addEventListener("load", () => alignCues(node.track, startMs), { signal, once: true });
    video.append(node);
    tracks.push({ node, id: subtitle.id });
  }
  if (!tracks.length) return;
  const loadSelected = () => {
    for (const track of tracks) {
      if (track.node.track.mode === "disabled" || track.source || track.loading) continue;
      track.loading = true;
      void prismClient.getSubtitleVtt(track.id, signal).then(blob => {
        if (signal.aborted) return;
        track.source = URL.createObjectURL(blob);
        track.node.src = track.source;
      }).catch(() => {
        if (!signal.aborted && track.node.track.mode === "showing") {
          onError(`Could not load ${track.node.label} subtitles. Select the track again to retry.`);
        }
      }).finally(() => { track.loading = false; });
    }
  };
  video.textTracks.addEventListener("change", loadSelected, { signal });
  const ready = () => {
    if (selectedId !== undefined) {
      for (const { node, id } of tracks) node.track.mode = id === selectedId ? "showing" : "disabled";
    }
    activeSidecars.set(video, tracks);
    let previous = selectedSidecar(video);
    video.textTracks.addEventListener("change", () => {
      const current = selectedSidecar(video);
      if (current === previous || current === undefined || video.readyState < video.HAVE_METADATA) return;
      previous = current;
      options.onSelection(current === null ? "off" : subtitles.find(track => track.id === current)?.language);
    }, { signal });
    loadSelected();
  };
  if (video.readyState >= video.HAVE_FUTURE_DATA) ready();
  else video.addEventListener("canplay", ready, { signal, once: true });
  signal.addEventListener("abort", () => {
    activeSidecars.delete(video);
    for (const { node, source } of tracks) {
      node.remove();
      if (source) URL.revokeObjectURL(source);
    }
  }, { once: true });
}
