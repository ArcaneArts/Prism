import type { ClientCapabilitiesDto, MediaFileDto, S3DecryptionParamsDto } from "@prism/api-client";
import { EARLY_END_MS } from "./mediaTimeline";

export type PlayerEngineKind = "html5" | "mpv";

export interface PlayerTrack {
  readonly id: number;
  readonly sourceIndex?: number;
  readonly sidecarId?: string;
  readonly trackType: "video" | "audio" | "sub";
  readonly title: string | null;
  readonly lang: string | null;
  readonly codec: string | null;
  readonly selected: boolean;
}

export type PlayerEngineEvent =
  | { readonly kind: "position"; readonly positionMs: number }
  | { readonly kind: "duration"; readonly durationMs: number }
  | { readonly kind: "tracks"; readonly tracks: readonly PlayerTrack[] }
  | { readonly kind: "buffering"; readonly buffering: boolean }
  | { readonly kind: "paused"; readonly paused: boolean }
  | { readonly kind: "rate"; readonly rate: number }
  | { readonly kind: "eof" }
  | { readonly kind: "playbackError"; readonly message: string }
  | { readonly kind: "error"; readonly message: string };

export interface NativeMpvTrackPayload {
  readonly id: number;
  readonly source_index?: number | null;
  readonly sidecar_id?: string | null;
  readonly track_type: string;
  readonly title: string | null;
  readonly lang: string | null;
  readonly codec: string | null;
  readonly selected: boolean;
}

export type NativeMpvEventPayload =
  | { readonly kind: "position"; readonly position_ms: number }
  | { readonly kind: "duration"; readonly duration_ms: number }
  | { readonly kind: "tracks"; readonly tracks: readonly NativeMpvTrackPayload[] }
  | { readonly kind: "buffering"; readonly buffering: boolean }
  | { readonly kind: "paused"; readonly paused: boolean }
  | { readonly kind: "eof" }
  | { readonly kind: "playback_error"; readonly message: string }
  | { readonly kind: "error"; readonly message: string };

/** A sidecar subtitle file for mpv to add once the video is open. */
export interface PlayerSidecarSubtitle {
  readonly id: string;
  readonly selected: boolean;
  /** Absolute URL mpv can fetch (the worker's subtitle URL with its token). */
  readonly url: string;
  readonly title?: string | null;
  readonly lang?: string | null;
}

type MpvLoadMode = "play" | "paused" | "renew" | { select_audio: { index: number; paused: boolean } };

export interface NativeMpvBridge {
  load(opts: {
    url: string;
    mode?: MpvLoadMode;
    startPositionMs?: number;
    streamStartMs?: number;
    subtitles?: readonly PlayerSidecarSubtitle[];
  }): Promise<void>;
  play(): Promise<void>;
  pause(): Promise<void>;
  seek(positionMs: number): Promise<void>;
  setAudioTrack(trackId: number | null): Promise<readonly NativeMpvTrackPayload[] | void>;
  setSubtitleTrack(trackId: number | null): Promise<readonly NativeMpvTrackPayload[] | void>;
  setVolume(volume0To100: number): Promise<void>;
  setRate(rate: number): Promise<void>;
  stop(): Promise<void>;
  subscribe(listener: (event: NativeMpvEventPayload) => void): () => void;
}

export interface PlayerEngineLoadOptions {
  readonly url: string;
  readonly mode?: MpvLoadMode;
  readonly startPositionMs: number;
  readonly decryption?: S3DecryptionParamsDto | null;
  /** mpv only: sidecar subtitles to add as tracks (HTML5 uses `<track>` elements). */
  readonly subtitles?: readonly PlayerSidecarSubtitle[];
}

export interface PlayerEngine {
  readonly kind: PlayerEngineKind;
  load(opts: PlayerEngineLoadOptions): Promise<void>;
  play(): Promise<void>;
  pause(): Promise<void>;
  seek(positionMs: number): Promise<void>;
  setAudioTrack(trackId: number | null): Promise<void>;
  setSubtitleTrack(trackId: number | null): Promise<void>;
  /** Normalized volume in `[0, 1]`. */
  setVolume(volume: number): Promise<void>;
  setRate(rate: number): Promise<void>;
  subscribe(listener: (event: PlayerEngineEvent) => void): () => void;
  destroy(): Promise<void>;
}

function normalizeTrackType(raw: string): "video" | "audio" | "sub" | null {
  if (raw === "video" || raw === "audio" || raw === "sub") return raw;
  return null;
}

export function mapNativeMpvTracks(raw: readonly NativeMpvTrackPayload[]): PlayerTrack[] {
  const out: PlayerTrack[] = [];
  for (const t of raw) {
    const trackType = normalizeTrackType(t.track_type);
    if (!trackType) continue;
    out.push({
      id: t.id,
      ...(t.source_index != null && { sourceIndex: t.source_index }),
      ...(t.sidecar_id != null && { sidecarId: t.sidecar_id }),
      trackType,
      title: t.title,
      lang: t.lang,
      codec: t.codec,
      selected: t.selected,
    });
  }
  return out;
}

export function mapNativeMpvEvent(payload: NativeMpvEventPayload): PlayerEngineEvent {
  switch (payload.kind) {
    case "position":
      return { kind: "position", positionMs: payload.position_ms };
    case "duration":
      return { kind: "duration", durationMs: payload.duration_ms };
    case "tracks":
      return { kind: "tracks", tracks: mapNativeMpvTracks(payload.tracks) };
    case "buffering":
      return { kind: "buffering", buffering: payload.buffering };
    case "paused":
      return { kind: "paused", paused: payload.paused };
    case "eof":
      return { kind: "eof" };
    case "playback_error":
      return { kind: "playbackError", message: payload.message };
    case "error":
      return { kind: "error", message: payload.message };
    default: {
      const _exhaustive: never = payload;
      return _exhaustive;
    }
  }
}

interface MpvHlsTimeline {
  readonly startMs: number;
  readonly durationMs: number | null;
  readonly reopen: (positionMs: number, state?: { paused: boolean }) => void;
}

interface MpvStream {
  readonly hls?: MpvHlsTimeline;
  /** mpv takes data it can't fetch for the end of the film. True if that wasn't the end. */
  readonly endedEarly?: (positionMs: number) => Promise<boolean>;
}

/** Playback this close after a seek's target has arrived there. */
const SEEK_ARRIVED_MS = 10_000;

export function createMpvPlayerEngine(bridge: NativeMpvBridge, { hls, endedEarly }: MpvStream = {}): PlayerEngine {
  const listeners = new Set<(event: PlayerEngineEvent) => void>();
  const latest = new Map<PlayerEngineEvent["kind"], PlayerEngineEvent>();
  let lastSeekableMs = -1;
  let transportRevision = 0;
  const fileTime = (ms: number) => Math.max(0, Math.min(Math.round(ms), hls?.durationMs || Infinity));
  const publish = (event: PlayerEngineEvent) => {
    latest.delete(event.kind);
    latest.set(event.kind, event);
    for (const listener of listeners) listener(event);
  };
  const publishEnd = () => {
    seekingToMs = null;
    transportRevision++;
    publish({ kind: "paused", paused: true });
    publish({ kind: "eof" });
  };
  /** Unknown lengths are taken at mpv's word. */
  const isEnd = (positionMs: number) => {
    const duration = latest.get("duration");
    return duration?.kind !== "duration" || positionMs >= duration.durationMs - EARLY_END_MS;
  };
  // While asking whether an end was real, mpv's own pause at that end is not the viewer's.
  let askedAt = -1;
  // A seek past what mpv has read ends where that stops when the rest can't be fetched. mpv shows
  // the target at once, so only playing on from there means that it got there.
  let seekingToMs: number | null = null;
  /** What a Play or Pause still under way asks for. */
  let pressed: PlayerEngineEvent | null = null;
  const unsubscribeBridge = bridge.subscribe((raw) => {
    if (raw.kind === "position" && latest.has("eof")) return;
    if (raw.kind === "paused" && askedAt === transportRevision) return;
    if (raw.kind === "eof") {
      const position = latest.get("position");
      const at = seekingToMs ?? (position?.kind === "position" ? position.positionMs : null);
      if (at !== null && !isEnd(at) && endedEarly) {
        const revision = askedAt = ++transportRevision;
        // Play on a lost stream ends it before mpv says that it plays.
        if (pressed) publish(pressed);
        void endedEarly(at).then((lost) => {
          if (!lost && revision === transportRevision) publishEnd();
        });
      } else {
        publishEnd();
      }
      return;
    }
    if (raw.kind === "position" && seekingToMs !== null) {
      const at = (hls?.startMs ?? 0) + raw.position_ms;
      // In a file it can also jump to the end instead. Reporting that would count it as watched.
      if (!hls && isEnd(at) && !isEnd(seekingToMs)) return;
      const past = at - seekingToMs;
      if (past > 500 && past < SEEK_ARRIVED_MS) seekingToMs = null;
    }
    if (hls && raw.kind === "position") {
      lastSeekableMs = Math.max(lastSeekableMs, raw.position_ms);
      publish({ kind: "position", positionMs: fileTime(hls.startMs + raw.position_ms) });
    } else if (hls && raw.kind === "duration") {
      lastSeekableMs = Math.max(lastSeekableMs, raw.duration_ms - 1);
    } else {
      publish(mapNativeMpvEvent(raw));
    }
  });

  const seekWithinStream = async (target: number) => {
    const localMs = target - (hls?.startMs ?? 0);
    if (hls && (localMs < 0 || localMs > lastSeekableMs)) return false;
    const ended = latest.delete("eof");
    try {
      await bridge.seek(localMs);
      return true;
    } catch (error) {
      if (ended) latest.set("eof", { kind: "eof" });
      if (hls) return false;
      throw error;
    }
  };

  const setPaused = async (paused: boolean) => {
    const revision = ++transportRevision;
    if (!paused && latest.has("eof")) {
      const rewound = await seekWithinStream(0);
      if (revision !== transportRevision) return;
      if (!rewound) return hls?.reopen(0, { paused: false });
    }
    const previous = latest.get("paused");
    const press: PlayerEngineEvent = { kind: "paused", paused };
    pressed = press;
    try {
      await (paused ? bridge.pause() : bridge.play());
    } finally {
      if (pressed === press) pressed = null;
    }
    if (revision === transportRevision && previous === latest.get("paused")) publish(press);
  };

  return {
    kind: "mpv",
    async load(opts) {
      const revision = ++transportRevision;
      seekingToMs = null;
      if (opts.mode !== "renew") latest.clear();
      lastSeekableMs = -1;
      if (hls?.durationMs) publish({ kind: "duration", durationMs: hls.durationMs });
      const localMs = fileTime(opts.startPositionMs) - (hls?.startMs ?? 0);
      await bridge.load({
        url: opts.url,
        mode: opts.mode,
        startPositionMs: localMs > 0 ? localMs : undefined,
        streamStartMs: hls?.startMs,
        subtitles: opts.subtitles,
      });
      const paused = opts.mode === "paused" || (typeof opts.mode === "object" && opts.mode.select_audio.paused);
      if (paused && revision === transportRevision && !latest.has("paused")) {
        publish({ kind: "paused", paused: true });
      }
    },
    play: () => setPaused(false),
    pause: () => setPaused(true),
    async seek(positionMs) {
      const target = fileTime(positionMs);
      seekingToMs = target;
      if (!(await seekWithinStream(target))) hls?.reopen(target);
    },
    async setAudioTrack(trackId) {
      const updated = await bridge.setAudioTrack(trackId);
      if (updated) publish({ kind: "tracks", tracks: mapNativeMpvTracks(updated) });
    },
    async setSubtitleTrack(trackId) {
      const updated = await bridge.setSubtitleTrack(trackId);
      if (updated) publish({ kind: "tracks", tracks: mapNativeMpvTracks(updated) });
    },
    setVolume: (volume) => bridge.setVolume(Math.max(0, Math.min(1, volume)) * 100),
    async setRate(rate) {
      await bridge.setRate(rate);
      publish({ kind: "rate", rate });
    },
    subscribe(listener) {
      listeners.add(listener);
      for (const event of latest.values()) listener(event);
      return () => {
        listeners.delete(listener);
      };
    },
    async destroy() {
      transportRevision++;
      unsubscribeBridge();
      listeners.clear();
      latest.clear();
      await bridge.stop().catch(() => undefined);
    },
  };
}

/** What the browser's `<video>` plays without the worker transcoding. */
export const HTML5_CAPABILITIES: ClientCapabilitiesDto = {
  video_codecs: ["h264", "vp9", "av1"],
  audio_codecs: ["aac", "opus", "mp3"],
  containers: ["mp4", "webm"],
  supports_s3_direct_decrypt: true,
  max_bitrate_bps: null,
};

const AAC_MP4 = 'audio/mp4; codecs="mp4a.40.2"';
export type MissingDirectCodec = "h264" | "aac";

export function missingDirectCodec(
  video: Pick<HTMLVideoElement, "videoWidth" | "canPlayType"> & { webkitAudioDecodedByteCount?: number },
  file: Pick<MediaFileDto, "video_codec" | "audio_codec" | "audio_streams">,
  audioIndex: number | null,
): MissingDirectCodec | null {
  if (!video.videoWidth) {
    return /^(h264|h\.264|avc|avc1)$/i.test(file.video_codec ?? "") ? "h264" : null;
  }
  if (video.webkitAudioDecodedByteCount !== 0) return null;
  const track = file.audio_streams?.find((stream) => audioIndex === null ? stream.is_default : stream.index === audioIndex);
  const codec = !track && audioIndex === null ? file.audio_codec : track?.codec;
  return /^(aac|mp4a)$/i.test(codec ?? "") && !video.canPlayType(AAC_MP4) ? "aac" : null;
}

export function compatibleHlsRetry(
  supports: (type: string) => boolean,
  original: ClientCapabilitiesDto = HTML5_CAPABILITIES,
  missing?: MissingDirectCodec,
): ClientCapabilitiesDto | null {
  const useVp9 = original.video_codecs.includes("h264") && original.video_codecs.includes("vp9") &&
    !supports('video/mp4; codecs="avc1.42E01E"') && supports('video/mp4; codecs="vp09.00.10.08"');
  const useOpus = original.audio_codecs.includes("aac") && original.audio_codecs.includes("opus") &&
    !supports(AAC_MP4) && supports('audio/mp4; codecs="opus"');
  if (!useVp9 && !useOpus) return null;
  if (missing === "h264" && !useVp9) return null;
  if (missing === "aac" && !useOpus) return null;
  return {
    ...original,
    supports_s3_direct_decrypt: false,
    video_codecs: original.video_codecs.filter((codec) => !useVp9 || codec !== "h264"),
    audio_codecs: original.audio_codecs.filter((codec) => !useOpus || codec !== "aac"),
  };
}

/** libmpv decodes through FFmpeg, so the worker can send nearly any file as it is. */
export const MPV_CAPABILITIES: ClientCapabilitiesDto = {
  video_codecs: ["h264", "hevc", "av1", "vp9", "vp8", "mpeg2video", "mpeg4", "vc1"],
  audio_codecs: ["aac", "opus", "mp3", "ac3", "eac3", "dts", "truehd", "flac", "vorbis", "alac", "pcm_s16le", "pcm_s24le"],
  containers: ["mp4", "mkv", "webm", "mov", "avi", "ts", "m2ts"],
  supports_s3_direct_decrypt: true,
  max_bitrate_bps: null,
};

export type MpvStartResult =
  | { readonly ok: true; readonly engine: PlayerEngine }
  | { readonly ok: false; readonly error: string };

/**
 * Starts mpv on `opts.url`. There is no availability check first: the load itself is the test,
 * and when it throws (libmpv missing, a symbol mismatch, a bad URL) the caller gets that exact
 * message back so it can show it and play with HTML5 instead.
 */
export async function startMpvEngine(
  bridge: NativeMpvBridge,
  opts: PlayerEngineLoadOptions,
  stream?: MpvStream,
): Promise<MpvStartResult> {
  const engine = createMpvPlayerEngine(bridge, stream);
  try {
    await engine.load(opts);
    return { ok: true, engine };
  } catch (err) {
    await engine.destroy();
    const message = err instanceof Error ? err.message : typeof err === "string" ? err : String(err);
    return { ok: false, error: message || "mpv failed to start" };
  }
}

export function createHtml5PlayerEngine(video: HTMLVideoElement): PlayerEngine {
  const listeners = new Set<(event: PlayerEngineEvent) => void>();
  const emit = (evt: PlayerEngineEvent) => {
    for (const fn of listeners) fn(evt);
  };

  const onTimeUpdate = () => {
    emit({ kind: "position", positionMs: Math.round(video.currentTime * 1000) });
  };
  const onDurationChange = () => {
    if (Number.isFinite(video.duration) && video.duration > 0) {
      emit({ kind: "duration", durationMs: Math.round(video.duration * 1000) });
    }
  };
  const onWaiting = () => emit({ kind: "buffering", buffering: true });
  const onPlaying = () => {
    emit({ kind: "buffering", buffering: false });
    emit({ kind: "paused", paused: false });
  };
  const onPause = () => emit({ kind: "paused", paused: true });
  const onEnded = () => emit({ kind: "eof" });
  const onError = () => {
    emit({ kind: "error", message: video.error?.message || "HTML5 video playback error" });
  };

  video.addEventListener("timeupdate", onTimeUpdate);
  video.addEventListener("durationchange", onDurationChange);
  video.addEventListener("waiting", onWaiting);
  video.addEventListener("playing", onPlaying);
  video.addEventListener("pause", onPause);
  video.addEventListener("ended", onEnded);
  video.addEventListener("error", onError);

  return {
    kind: "html5",
    async load(opts) {
      video.src = opts.url;
      if (opts.startPositionMs > 0) {
        video.currentTime = opts.startPositionMs / 1000;
      }
    },
    async play() {
      await video.play();
    },
    async pause() {
      video.pause();
    },
    async seek(positionMs) {
      video.currentTime = Math.max(0, positionMs) / 1000;
    },
    async setAudioTrack() {
      // Standard HTMLVideoElement multi-audio switching is limited across browsers.
    },
    async setSubtitleTrack(trackId) {
      const tracks = video.textTracks;
      for (let i = 0; i < tracks.length; i++) {
        const track = tracks[i];
        if (!track) continue;
        track.mode = trackId !== null && i + 1 === trackId ? "showing" : "disabled";
      }
    },
    async setVolume(volume) {
      video.volume = Math.max(0, Math.min(1, volume));
    },
    async setRate(rate) {
      video.playbackRate = rate;
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    async destroy() {
      video.removeEventListener("timeupdate", onTimeUpdate);
      video.removeEventListener("durationchange", onDurationChange);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("ended", onEnded);
      video.removeEventListener("error", onError);
      listeners.clear();
    },
  };
}
