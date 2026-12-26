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
  const kind = full.length ? full : matches;
  // A subtitle file next to the video wins over a track inside it.
  const separate = kind.filter(track => track.stream_index == null);
  const choices = separate.length ? separate : kind;
  return (choices.find(track => track.is_default) ?? choices[0])?.id;
}

export function selectedSidecar(video: HTMLVideoElement | null, fallback?: string | null) {
  const captions = video && activeCaptions.get(video);
  if (!captions?.length) return fallback;
  return captions.find(({ track }) => track.mode === "showing")?.id ?? null;
}

type FetchedCaption = { track: TextTrack; id: string; node: HTMLTrackElement; subtitle: SubtitleTrackDto; loading?: boolean; source?: string };
/** Either a WebVTT file fetched for a `<track>`, or a track the browser reads out of the video itself. */
type Caption = FetchedCaption | { track: TextTrack; id: string; node?: undefined };
const activeCaptions = new WeakMap<HTMLVideoElement, Caption[]>();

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

/** WebKit lists an MP4's own text tracks, and only those have an id. Offering them again would show each twice. */
function takeOwnTrack(own: TextTrack[], { language }: SubtitleTrackDto) {
  const index = own.findIndex(track => baseLanguage(track.language || "und") === baseLanguage(language || "und"));
  return index < 0 ? undefined : own.splice(index, 1)[0];
}

export function attachVideoSubtitles(video: HTMLVideoElement, subtitles: readonly SubtitleTrackDto[], options: {
  mediaFileId: string;
  onError: (message: string) => void;
  onSlow: (message: string) => void;
  onSelection: (language: string | null | undefined) => void;
  selectedId?: string | null;
  signal: AbortSignal;
}) {
  const { mediaFileId, onError, onSlow, selectedId, signal } = options;
  const choices = subtitles.filter(browserTrack);
  if (signal.aborted || !choices.length) return;
  const startMs = mediaStartMs(video);
  const captions: Caption[] = [];
  // Browsers choose among new tracks by themselves, so add all of them before the video can play.
  for (const subtitle of choices) {
    const node = document.createElement("track");
    node.kind = "subtitles";
    node.label = subtitle.label;
    node.srclang = subtitle.language ?? "en";
    node.default = selectedId === undefined && subtitle.is_default && subtitle.stream_index == null;
    if (startMs > 0) node.addEventListener("load", () => alignCues(node.track, startMs), { signal, once: true });
    video.append(node);
    captions.push({ node, track: node.track, id: subtitle.id, subtitle });
  }
  const load = async (caption: FetchedCaption) => {
    const { id, label, stream_index } = caption.subtitle;
    const wanted = () => !signal.aborted && caption.track.mode === "showing";
    caption.loading = true;
    const slow = setTimeout(() => {
      if (stream_index != null && wanted()) onSlow(`Reading ${label} subtitles from the video. They appear when ready.`);
    }, 3000);
    try {
      const blob = await (stream_index == null
        ? prismClient.getSubtitleVtt(id, signal)
        : prismClient.getEmbeddedSubtitleVtt(mediaFileId, stream_index, signal));
      if (signal.aborted) return;
      caption.source = URL.createObjectURL(blob);
      caption.node.src = caption.source;
    } catch {
      if (wanted()) onError(`Could not load ${label} subtitles. Select the track again to retry.`);
    } finally {
      clearTimeout(slow);
      caption.loading = false;
    }
  };
  const loadSelected = () => {
    for (const caption of captions) {
      if (!caption.node || caption.track.mode === "disabled" || caption.source || caption.loading) continue;
      // Until the video can play, the browser may still list this track itself.
      if (caption.subtitle.stream_index == null || activeCaptions.get(video) === captions) void load(caption);
    }
  };
  let settle = () => {};
  video.textTracks.addEventListener("change", () => { settle(); loadSelected(); }, { signal });
  const ready = () => {
    // The browser knows by now whether it can read the video's own tracks.
    const inside = Array.from(video.textTracks).filter(track => track.id);
    const own = inside.filter(track => track.kind === "subtitles" || track.kind === "captions");
    captions.forEach((caption, index) => {
      if (!caption.node || caption.subtitle.stream_index == null) return;
      const track = takeOwnTrack(own, caption.subtitle);
      if (!track) return;
      caption.node.remove();
      captions[index] = { track, id: caption.id };
    });
    if (selectedId !== undefined) {
      for (const { track, id } of captions) track.mode = id === selectedId ? "showing" : "disabled";
    } else if (!captions.some(({ track }) => track.mode === "showing")) {
      const initial = choices.find(subtitle => subtitle.is_default);
      const caption = captions.find(({ id }) => id === initial?.id);
      if (caption) caption.track.mode = "showing";
    }
    activeCaptions.set(video, captions);
    let previous = selectedSidecar(video);
    // Browsers add a second track to the one showing: Chromium the next in the list, WebKit one with
    // only forced captions, and then it plays no other of the video's own tracks.
    const keepOne = () => {
      const showing = captions.filter(({ track }) => track.mode === "showing");
      const chosen = showing.find(({ id }) => id === previous) ?? showing[0];
      if (!chosen) return;
      for (const track of [...captions.map(caption => caption.track), ...inside]) {
        if (track !== chosen.track && track.mode !== "disabled") track.mode = "disabled";
      }
    };
    keepOne();
    settle = () => {
      keepOne();
      const current = selectedSidecar(video);
      if (current === previous || current === undefined || video.readyState < video.HAVE_METADATA) return;
      previous = current;
      options.onSelection(current === null ? "off" : subtitles.find(track => track.id === current)?.language);
    };
    loadSelected();
  };
  if (video.readyState >= video.HAVE_FUTURE_DATA) ready();
  else video.addEventListener("canplay", ready, { signal, once: true });
  signal.addEventListener("abort", () => {
    activeCaptions.delete(video);
    for (const { node, ...caption } of captions) {
      node?.remove();
      if ("source" in caption && caption.source) URL.revokeObjectURL(caption.source);
    }
  }, { once: true });
}
