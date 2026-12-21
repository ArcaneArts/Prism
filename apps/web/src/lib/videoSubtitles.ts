import type { SubtitleTrackDto } from "@prism/api-client";
import { mediaStartMs } from "@prism/player";
import { prismClient } from "./store";

export function subtitleUrl(subtitle: SubtitleTrackDto, accessToken: string | null) {
  const url = new URL(prismClient.absoluteUrl(subtitle.url));
  url.searchParams.set("token", accessToken ?? "");
  return url.href;
}

export function selectedSidecar(video: HTMLVideoElement | null, fallback?: string | null) {
  const tracks = video && activeSidecars.get(video);
  if (!tracks?.length) return fallback;
  return tracks.find(({ node }) => node.track.mode === "showing")?.id ?? null;
}

type Sidecar = { node: HTMLTrackElement; id: string };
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
  accessToken: string | null;
  selectedId?: string | null;
  signal: AbortSignal;
}) {
  const { accessToken, selectedId, signal } = options;
  const startMs = mediaStartMs(video);
  const tracks: Sidecar[] = [];
  for (const subtitle of subtitles) {
    if (subtitle.format !== "srt" && subtitle.format !== "vtt") continue;
    const node = document.createElement("track");
    node.kind = "subtitles";
    node.label = subtitle.label;
    node.srclang = subtitle.language ?? "en";
    node.default = selectedId === undefined && subtitle.is_default;
    if (startMs > 0) node.addEventListener("load", () => alignCues(node.track, startMs), { signal, once: true });
    node.src = subtitleUrl(subtitle, accessToken);
    video.append(node);
    tracks.push({ node, id: subtitle.id });
  }
  if (!tracks.length) return;
  video.addEventListener("canplay", () => {
    if (selectedId !== undefined) {
      for (const { node, id } of tracks) node.track.mode = id === selectedId ? "showing" : "disabled";
    }
    activeSidecars.set(video, tracks);
  }, { signal, once: true });
  signal.addEventListener("abort", () => {
    activeSidecars.delete(video);
    for (const { node } of tracks) node.remove();
  }, { once: true });
}
