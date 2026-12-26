import { describe, expect, it, vi } from "vitest";
import {
  compatibleHlsRetry,
  HTML5_CAPABILITIES,
  missingDirectCodec,
  createMpvPlayerEngine,
  startMpvEngine,
  type NativeMpvBridge,
  type NativeMpvEventPayload,
  type PlayerEngineEvent,
} from "./playerEngine";

describe("missingDirectCodec", () => {
  const picture = { videoWidth: 320, canPlayType: () => "" } satisfies Pick<HTMLVideoElement, "videoWidth" | "canPlayType">;
  const silent = { ...picture, webkitAudioDecodedByteCount: 0 };
  const file = { video_codec: "h264", audio_codec: "aac" };

  it("needs a known picture track or a measured lack of decoded AAC", () => {
    const audioOnly = { ...picture, videoWidth: 0, webkitAudioDecodedByteCount: 6000 };
    expect(missingDirectCodec(audioOnly, file, null)).toBe("h264");
    expect(missingDirectCodec(audioOnly, { audio_codec: "opus" }, null)).toBeNull();
    expect(missingDirectCodec(silent, { video_codec: "vp9" }, null)).toBeNull();
    expect(missingDirectCodec(silent, file, null)).toBe("aac");
    expect(missingDirectCodec(picture, file, null)).toBeNull();
    expect(missingDirectCodec({ ...silent, canPlayType: () => "probably" }, file, null)).toBeNull();
    expect(missingDirectCodec({ ...picture, webkitAudioDecodedByteCount: 1 }, file, null)).toBeNull();
  });

  it("uses the selected or default track, not another track's codec", () => {
    const mixed = { ...file, audio_streams: [
      { index: 1, codec: "aac", is_default: false },
      { index: 3, codec: "opus", is_default: true },
    ] };
    expect(missingDirectCodec(silent, mixed, null)).toBeNull();
    expect(missingDirectCodec(silent, mixed, 1)).toBe("aac");
    expect(missingDirectCodec(silent, mixed, 2)).toBeNull();
  });
});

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

  it("does not replace only the working track after partial playback", () => {
    const onlyOpus = (type: string) => type.includes("opus");
    const onlyVp9 = (type: string) => type.includes("vp09");
    expect(compatibleHlsRetry(onlyOpus, HTML5_CAPABILITIES, "h264")).toBeNull();
    expect(compatibleHlsRetry(onlyVp9, HTML5_CAPABILITIES, "aac")).toBeNull();
    expect(compatibleHlsRetry(onlyOpus, HTML5_CAPABILITIES, "aac")?.audio_codecs).toEqual(["opus", "mp3"]);
    expect(compatibleHlsRetry(onlyVp9, HTML5_CAPABILITIES, "h264")?.video_codecs).toEqual(["vp9", "av1"]);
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
          { id: 3, sidecar_id: "s1", track_type: "sub", title: "English", lang: "eng", codec: "subrip", selected: trackId === 3 },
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

    const subtitles = [{ id: "s1", selected: false, url: "http://w/api/v1/subtitles/s1?format=vtt&token=t", title: "English (Forced)", lang: "en" }];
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
          { id: 3, sidecarId: "s1", trackType: "sub", title: "English", lang: "eng", codec: "subrip", selected: true },
        ],
      },
      { kind: "rate", rate: 1.5 },
      { kind: "paused", paused: true },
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

  it("rewinds on Play after EOF but respects an explicit seek before the next position event", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const seek = vi.fn<NativeMpvBridge["seek"]>().mockResolvedValue(undefined);
    const play = vi.fn<NativeMpvBridge["play"]>();
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), seek, play,
      subscribe: (listener) => { emit = listener; return vi.fn(); },
    });
    await engine.load({ url: "direct", startPositionMs: 2000 });
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    emit({ kind: "eof" });
    await engine.play();
    expect(seek.mock.calls).toEqual([[0]]);
    expect(play).toHaveBeenCalledTimes(1);
    emit({ kind: "position", position_ms: 50 });
    expect(events).toContainEqual({ kind: "paused", paused: false });
    const late = vi.fn();
    engine.subscribe(late);
    expect(late).toHaveBeenCalledWith({ kind: "paused", paused: false });
    expect(late).not.toHaveBeenCalledWith({ kind: "eof" });
    emit({ kind: "eof" });
    await engine.seek(5000);
    const afterSeek = vi.fn();
    engine.subscribe(afterSeek);
    expect(afterSeek).toHaveBeenCalledWith({ kind: "paused", paused: true });
    await engine.play();
    expect(events.at(-1)).toEqual({ kind: "paused", paused: false });
    expect(seek.mock.calls).toEqual([[0], [5000]]);
    expect(play).toHaveBeenCalledTimes(2);
    await engine.destroy();
  });

  it("does not report playing after a rejected or superseded replay", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    let finish = () => {};
    const play = vi.fn<NativeMpvBridge["play"]>()
      .mockRejectedValueOnce(new Error("play failed"))
      .mockImplementation(() => new Promise<void>((resolve) => { finish = resolve; }));
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), play,
      subscribe: (listener) => { emit = listener; return vi.fn(); },
    });
    const events = vi.fn();
    engine.subscribe(events);
    emit({ kind: "eof" });
    await expect(engine.play()).rejects.toThrow("play failed");
    const pending = engine.play();
    await engine.pause();
    finish();
    await pending;
    const replay = engine.play();
    emit({ kind: "eof" });
    finish();
    await replay;
    expect(events).not.toHaveBeenCalledWith({ kind: "paused", paused: false });
    await engine.destroy();
  });

  it.each(["conversion", "file"])("asks before calling a %s finished well short of its length", async (source) => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    let answer: (lost: boolean) => void = () => {};
    const endedEarly = vi.fn(() => new Promise<boolean>((resolve) => { answer = resolve; }));
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), seek: async () => {}, subscribe: (listener) => { emit = listener; return vi.fn(); },
    }, { hls: source === "file" ? undefined : { startMs: 0, durationMs: 60_000, reopen: vi.fn() }, endedEarly });
    await engine.load({ url: "film", startPositionMs: 0 });
    emit({ kind: "duration", duration_ms: source === "file" ? 60_000 : 20_000 });
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    const ended = () => events.filter((event) => event.kind === "eof" || event.kind === "paused");
    const settle = async (lost: boolean) => { answer(lost); await Promise.resolve(); await Promise.resolve(); };

    emit({ kind: "position", position_ms: 16_000 });
    emit({ kind: "eof" });
    // mpv holds the last frame by pausing itself. A replacement must not open paused for that.
    emit({ kind: "paused", paused: true });
    expect(ended()).toEqual([]);
    await settle(true);
    expect(ended()).toEqual([]);

    // The viewer moved on while the worker was answering.
    emit({ kind: "eof" });
    await engine.play();
    emit({ kind: "paused", paused: false });
    events.length = 0;
    await settle(false);
    expect(ended()).toEqual([]);
    emit({ kind: "paused", paused: true });
    expect(ended()).toEqual([{ kind: "paused", paused: true }]);
    events.length = 0;

    emit({ kind: "eof" });
    await settle(false);
    expect(ended()).toEqual([{ kind: "paused", paused: true }, { kind: "eof" }]);

    expect(endedEarly).toHaveBeenCalledTimes(3);
    await engine.destroy();
  });

  it.each([24_583, 90_005])("reports a seek that ran out of data at its target when mpv stops at %i ms", async (stopped) => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const endedEarly = vi.fn(async () => true);
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), seek: async () => {}, subscribe: (listener) => { emit = listener; return vi.fn(); },
    }, { endedEarly });
    await engine.load({ url: "film", startPositionMs: 0 });
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    emit({ kind: "duration", duration_ms: 90_000 });
    emit({ kind: "position", position_ms: 4_000 });
    await engine.seek(30_000);
    emit({ kind: "position", position_ms: 30_000 });
    emit({ kind: "position", position_ms: stopped });
    emit({ kind: "eof" });
    expect(events).not.toContainEqual({ kind: "position", positionMs: 90_005 });
    expect(events).not.toContainEqual({ kind: "eof" });
    expect(endedEarly).toHaveBeenLastCalledWith(30_000);
    await engine.seek(40_000);
    emit({ kind: "position", position_ms: 40_000 });
    emit({ kind: "position", position_ms: 40_600 });
    emit({ kind: "position", position_ms: 55_000 });
    emit({ kind: "eof" });
    expect(endedEarly).toHaveBeenLastCalledWith(55_000);
    await engine.destroy();
  });

  it("keeps a Play that finds its stream gone before mpv confirms it", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const seen: PlayerEngineEvent[] = [];
    const paused = () => seen.filter((event) => event.kind === "paused").at(-1);
    let state: PlayerEngineEvent | undefined;
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), subscribe: (listener) => { emit = listener; return vi.fn(); },
      play: async () => { emit({ kind: "eof" }); },
    }, { endedEarly: async () => { state = paused(); return true; } });
    await engine.load({ url: "film", startPositionMs: 0 });
    engine.subscribe((event) => seen.push(event));
    emit({ kind: "duration", duration_ms: 90_000 });
    emit({ kind: "position", position_ms: 30_000 });
    emit({ kind: "paused", paused: true });
    await engine.play();
    expect(state).toEqual({ kind: "paused", paused: false });
    await engine.pause();
    emit({ kind: "eof" });
    expect(state).toEqual({ kind: "paused", paused: true });
    await engine.destroy();
  });

  it("takes an end near the stated length at its word", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const endedEarly = vi.fn(async () => true);
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), subscribe: (listener) => { emit = listener; return vi.fn(); },
    }, { hls: { startMs: 40_000, durationMs: 60_000, reopen: vi.fn() }, endedEarly });
    await engine.load({ url: "film", startPositionMs: 40_000 });
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    emit({ kind: "position", position_ms: 18_500 });
    emit({ kind: "eof" });
    expect(events.slice(-2)).toEqual([{ kind: "paused", paused: true }, { kind: "eof" }]);
    expect(endedEarly).not.toHaveBeenCalled();
    await engine.destroy();
  });

  it("replays an offset conversion on the replacement engine, never the finished one", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const play = vi.fn<NativeMpvBridge["play"]>();
    const seek = vi.fn<NativeMpvBridge["seek"]>();
    const reopen = vi.fn();
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []), seek, play,
      subscribe: (listener) => { emit = listener; return vi.fn(); },
    }, { hls: { startMs: 58000, durationMs: 60000, reopen } });
    await engine.load({ url: "ending", startPositionMs: 58000 });
    emit({ kind: "position", position_ms: 1980 });
    emit({ kind: "paused", paused: true });
    emit({ kind: "eof" });
    emit({ kind: "position", position_ms: 2023 });
    const last: PlayerEngineEvent[] = [];
    engine.subscribe((event) => last.push(event));
    expect(last.at(-1)).toEqual({ kind: "eof" });
    await engine.play();
    expect(reopen.mock.calls).toEqual([[0, { paused: false }]]);
    expect(last.at(-1)).toEqual({ kind: "eof" });
    expect(seek).not.toHaveBeenCalled();
    expect(play).not.toHaveBeenCalled();
    await engine.destroy();
  });

  it("maps mpv time from a copied keyframe and reopens beyond the known playlist", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const load = vi.fn<NativeMpvBridge["load"]>();
    const seek = vi.fn<NativeMpvBridge["seek"]>().mockResolvedValue(undefined);
    const reopen = vi.fn();
    const engine = createMpvPlayerEngine({
      ...bridgeWith(load, []),
      seek,
      subscribe: (listener) => {
        emit = listener;
        return vi.fn();
      },
    }, { hls: { startMs: 20834, durationMs: 60000, reopen } });
    const subtitles = [{ id: "s2", selected: true, url: "french.vtt" }];
    await engine.load({ url: "remux", startPositionMs: 30328, subtitles });
    expect(load).toHaveBeenCalledWith({ url: "remux", startPositionMs: 9494, streamStartMs: 20834, subtitles });
    emit({ kind: "duration", duration_ms: 10417 });
    emit({ kind: "position", position_ms: 9494 });
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    expect(events).toEqual([{ kind: "duration", durationMs: 60000 }, { kind: "position", positionMs: 30328 }]);
    await engine.seek(25328);
    expect(seek).toHaveBeenCalledWith(4494);
    expect(reopen).not.toHaveBeenCalled();
    await engine.seek(0);
    await engine.seek(31251);
    await engine.seek(70000);
    expect(seek).toHaveBeenCalledTimes(1);
    expect(reopen.mock.calls).toEqual([[0], [31251], [60000]]);
    seek.mockRejectedValueOnce(new Error("not seekable"));
    await engine.seek(21500);
    expect(reopen).toHaveBeenLastCalledWith(21500);
    emit({ kind: "position", position_ms: 39200 });
    expect(events.at(-1)).toEqual({ kind: "position", positionMs: 60000 });
    await engine.destroy();
  });

  it("can return to the last paused frame without treating a growing playlist as a finished file", async () => {
    let emit: (event: NativeMpvEventPayload) => void = () => {};
    const seek = vi.fn<NativeMpvBridge["seek"]>().mockResolvedValue(undefined);
    const reopen = vi.fn();
    const engine = createMpvPlayerEngine({
      ...bridgeWith(async () => {}, []),
      seek,
      subscribe: (listener) => {
        emit = listener;
        return vi.fn();
      },
    }, { hls: { startMs: 20834, durationMs: null, reopen } });
    await engine.load({ url: "growing", startPositionMs: 29000 });
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    emit({ kind: "position", position_ms: 8166 });
    await engine.seek(24000);
    emit({ kind: "position", position_ms: 3166 });
    await engine.seek(29000);
    expect(seek.mock.calls).toEqual([[3166], [8166]]);
    expect(reopen).not.toHaveBeenCalled();
    emit({ kind: "duration", duration_ms: 10000 });
    expect(events.map((event) => event.kind)).toEqual(["position", "position"]);
    await engine.seek(30834);
    expect(reopen.mock.calls).toEqual([[30834]]);
    await engine.destroy();
  });

  it("preserves pause and speed only when replacing the same file's link", async () => {
    const load = vi.fn<NativeMpvBridge["load"]>();
    const engine = createMpvPlayerEngine(bridgeWith(load, []));
    await engine.load({ url: "first", startPositionMs: 7330, mode: "paused" });
    await engine.setRate(1.5);
    await engine.load({ url: "replacement", startPositionMs: 7330, mode: "renew" });
    expect(load).toHaveBeenLastCalledWith(expect.objectContaining({ mode: "renew", startPositionMs: 7330 }));
    const events: PlayerEngineEvent[] = [];
    engine.subscribe((event) => events.push(event));
    expect(events).toEqual([{ kind: "paused", paused: true }, { kind: "rate", rate: 1.5 }]);
    await engine.load({ url: "another movie", startPositionMs: 0 });
    const next = vi.fn();
    engine.subscribe(next);
    expect(next).not.toHaveBeenCalled();
    await engine.destroy();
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
