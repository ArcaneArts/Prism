import { describe, expect, it, vi } from "vitest";
import {
  compatibleHlsRetry,
  HTML5_CAPABILITIES,
  createMpvPlayerEngine,
  startMpvEngine,
  type NativeMpvBridge,
  type NativeMpvEventPayload,
  type PlayerEngineEvent,
} from "./playerEngine";

describe("compatibleHlsRetry", () => {
  it("drops only the rejected formats with a supported replacement", () => {
    const open = compatibleHlsRetry((type) => type.includes("vp09") || type.includes("opus"));
    expect(open?.video_codecs).toEqual(["vp9", "av1"]);
    expect(open?.audio_codecs).toEqual(["opus", "mp3"]);
    expect(open?.supports_s3_direct_decrypt).toBe(false);
    const audio = compatibleHlsRetry((type) => !type.includes("mp4a"));
    expect(audio?.video_codecs).toContain("h264");
    expect(audio?.audio_codecs).not.toContain("aac");
    expect(HTML5_CAPABILITIES.audio_codecs).toContain("aac");
    expect(HTML5_CAPABILITIES.video_codecs).toContain("h264");
  });

  it("does not repeat an unchanged request", () => {
    expect(compatibleHlsRetry(() => false)).toBeNull();
    expect(compatibleHlsRetry(() => true)).toBeNull();
  });

  it("keeps the audio player's formats and ignores video-only alternatives for songs", () => {
    const caps = { ...HTML5_CAPABILITIES, video_codecs: ["h264"], audio_codecs: ["aac", "flac", "opus"], containers: ["flac"] };
    expect(compatibleHlsRetry((type) => !type.includes("avc1"), caps)).toBeNull();
    const retry = compatibleHlsRetry((type) => type.includes("opus"), caps);
    expect(retry?.audio_codecs).toEqual(["flac", "opus"]);
    expect(retry?.containers).toEqual(["flac"]);
    expect(caps.audio_codecs).toContain("aac");
  });
});

describe("createMpvPlayerEngine", () => {
  it("Forwards load/seek/track/volume/rate commands and maps native events", async () => {
    let listener = null as ((evt: NativeMpvEventPayload) => void) | null;
    const calls: Array<[string, unknown]> = [];
    const bridge: NativeMpvBridge = {
      async load(opts) {
        calls.push(["load", opts]);
      },
      async play() {
        calls.push(["play", null]);
      },
      async pause() {
        calls.push(["pause", null]);
      },
      async seek(positionMs) {
        calls.push(["seek", positionMs]);
      },
      async setAudioTrack(trackId) {
        calls.push(["audio", trackId]);
        return [
          { id: 1, track_type: "video", title: null, lang: null, codec: "hevc", selected: true },
          { id: 2, source_index: 3, track_type: "audio", title: "Stereo", lang: "jpn", codec: "aac", selected: trackId === 2 },
        ];
      },
      async setSubtitleTrack(trackId) {
        calls.push(["sub", trackId]);
        return [
          { id: 3, track_type: "sub", title: "English", lang: "eng", codec: "subrip", selected: trackId === 3 },
        ];
      },
      async setVolume(volume0To100) {
        calls.push(["volume", volume0To100]);
      },
      async setRate(rate) {
        calls.push(["rate", rate]);
      },
      async stop() {
        calls.push(["stop", null]);
      },
      subscribe(fn) {
        listener = fn;
        return vi.fn();
      },
    };

    const engine = createMpvPlayerEngine(bridge);
    const received: PlayerEngineEvent[] = [];
    engine.subscribe((evt) => received.push(evt));

    const subtitles = [{ url: "http://w/api/v1/subtitles/s1?format=vtt&token=t", title: "English (Forced)", lang: "en" }];
    await engine.load({ url: "http://127.0.0.1:9999/stream/abc", startPositionMs: 2500, subtitles });
    listener?.({ kind: "duration", duration_ms: 120_000 });
    listener?.({ kind: "position", position_ms: 2_600 });
    listener?.({ kind: "buffering", buffering: true });
    await engine.setAudioTrack(2);
    await engine.setSubtitleTrack(3);
    await engine.setVolume(0.65);
    await engine.setRate(1.5);
    await engine.seek(15_400);
    listener?.({ kind: "eof" });
    await engine.destroy();

    expect(calls).toEqual([
      ["load", { url: "http://127.0.0.1:9999/stream/abc", startPositionMs: 2500, subtitles }],
      ["audio", 2],
      ["sub", 3],
      ["volume", 65],
      ["rate", 1.5],
      ["seek", 15_400],
      ["stop", null],
    ]);
    expect(received).toEqual([
      { kind: "duration", durationMs: 120_000 },
      { kind: "position", positionMs: 2_600 },
      { kind: "buffering", buffering: true },
      {
        kind: "tracks",
        tracks: [
          { id: 1, trackType: "video", title: null, lang: null, codec: "hevc", selected: true },
          { id: 2, sourceIndex: 3, trackType: "audio", title: "Stereo", lang: "jpn", codec: "aac", selected: true },
        ],
      },
      {
        kind: "tracks",
        tracks: [
          { id: 3, trackType: "sub", title: "English", lang: "eng", codec: "subrip", selected: true },
        ],
      },
      { kind: "rate", rate: 1.5 },
      { kind: "eof" },
    ]);
  });
});

describe("startMpvEngine", () => {
  const bridgeWith = (load: NativeMpvBridge["load"], log: string[]): NativeMpvBridge => ({
    load,
    play: async () => undefined,
    pause: async () => undefined,
    seek: async () => undefined,
    setAudioTrack: async () => undefined,
    setSubtitleTrack: async () => undefined,
    setVolume: async () => undefined,
    setRate: async () => undefined,
    stop: async () => void log.push("stop"),
    subscribe: () => () => void log.push("unsubscribe"),
  });

  it("returns the engine when the load succeeds", async () => {
    const log: string[] = [];
    const res = await startMpvEngine(bridgeWith(async () => undefined, log), { url: "http://x", startPositionMs: 0 });
    expect(res.ok).toBe(true);
    expect(log).toEqual([]);
  });

  it("replays early state and fatal errors only for the current load", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const bridge = bridgeWith(async ({ url }) => {
      if (url !== "first") return;
      emit({ kind: "duration", duration_ms: 24000 });
      emit({ kind: "position", position_ms: 1000 });
      emit({ kind: "position", position_ms: 1250 });
      emit({ kind: "error", message: "missing subtitle" });
      emit({ kind: "playback_error", message: "loading failed" });
    }, []);
    bridge.subscribe = (listener) => {
      emit = listener;
      return vi.fn();
    };
    const engine = createMpvPlayerEngine(bridge);
    await engine.load({ url: "first", startPositionMs: 0 });
    const events: PlayerEngineEvent[] = [];
    const unsubscribe = engine.subscribe((event) => events.push(event));
    expect(events).toEqual([
      { kind: "duration", durationMs: 24000 },
      { kind: "position", positionMs: 1250 },
      { kind: "error", message: "missing subtitle" },
      { kind: "playbackError", message: "loading failed" },
    ]);
    unsubscribe();
    await engine.load({ url: "next", startPositionMs: 0 });
    const next = vi.fn();
    engine.subscribe(next);
    expect(next).not.toHaveBeenCalled();
    await engine.destroy();
  });

  it("hands back the loader's own message and tears down when the load fails", async () => {
    const log: string[] = [];
    // Tauri rejects invoke() with the command's Err(String), not an Error.
    const realError =
      "Failed to load libmpv (libmpv.2.dylib: dlopen(libmpv.2.dylib, 0x0005): tried: 'libmpv.2.dylib' (no such file))";
    const res = await startMpvEngine(
      bridgeWith(() => Promise.reject(realError), log),
      { url: "http://x", startPositionMs: 0 },
    );
    expect(res).toEqual({ ok: false, error: realError });
    expect(log).toEqual(["unsubscribe", "stop"]);
  });
});
