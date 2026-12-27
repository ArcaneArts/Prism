import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type AudioHTMLAttributes } from "react";
import type { ClientCapabilitiesDto, LoudnessDto, MediaItemDetailDto } from "@prism/api-client";
import {
  SilenceSkipper,
  compatibleHlsRetry,
  findActiveChapter,
  mediaDurationMs,
  mediaPositionMs,
  normalizationGainDb,
  seekMediaMs,
  type NormalizationMode,
} from "@prism/player";
import type { AudioQueueItem } from "@prism/player";
import { useLatest } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { installMediaSessionHandlers, publishMediaSession } from "../../../lib/mediaSession";
import { extra, itemDetail } from "../../../lib/downloads";
import { audioRemoteCommandTarget, listenForMobileCommands } from "../../../lib/mobileBridge";
import { useAirPlay, useCasting, type AfterCast } from "../../cast";
import { AudioNormalizer } from "../../../lib/normalizer";
import { usePlaybackPreferences } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { progressOwner, saveProgress } from "../../../lib/progressSync";
import { createMediaPlayback, type MediaPlayback } from "../../../lib/mediaPlayback";
import { usePlayerPresence } from "../../../lib/playerPresence";
import { attachWorkerHls } from "../../../lib/workerHls";
import { resumedInVain, watchWorkerFile, type Resumed } from "../../../lib/workerStream";
import { keepLinkFresh, swapMediaSource } from "../../../lib/linkRenewal";
import { failQueueMove, queueMoveStage, reportQueueMoveAccepted } from "./queueMove";

const SPOKEN_WORD_KINDS = new Set(["audiobook", "podcast_episode", "audio_podcast", "podcast"]);
const LISTEN_CAPABILITIES: ClientCapabilitiesDto = {
  video_codecs: ["h264"],
  audio_codecs: ["mp3", "aac", "flac", "opus", "vorbis", "pcm"],
  containers: ["mp3", "flac", "mp4", "m4a", "m4b", "opus", "ogg", "wav", "webm"],
  supports_s3_direct_decrypt: true,
  max_bitrate_bps: null,
};

/** Absolute cover URL for a queue entry (the artifact route needs no token). */
export function queueCoverUrl(item: Pick<AudioQueueItem, "posterArtifactId">): string | null {
  return item.posterArtifactId ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.posterArtifactId}`) : null;
}

/**
 * Publishes the current item to the OS: the native lock screen / Control Center / CarPlay (and
 * through them an AirPlay receiver) in the mobile shells, the Media Session elsewhere. Spoken word
 * gets 15s/30s skips instead of next/previous.
 */
function publishNowPlaying(item: AudioQueueItem, playing: boolean, fallbackDurationMs: number | null | undefined) {
  const s = useAudioStore.getState();
  const durationMs = s.durationMs > 0 ? s.durationMs : fallbackDurationMs ?? null;
  const artworkUrl = queueCoverUrl(item);
  // A track's subtitle is its album; other kinds use it for the show or series.
  const album = item.itemKind === "track" ? item.subtitle ?? null : null;
  const artist = item.authorOrArtist ?? null;
  void window.__PRISM_PLATFORM__?.updateNowPlaying?.(item.title, artist, playing, {
    durationMs,
    positionMs: s.positionMs,
    playbackRate: s.playbackRate,
    spokenWord: SPOKEN_WORD_KINDS.has(item.itemKind),
    artworkUrl,
    album,
  }).catch(() => {});
  publishMediaSession({
    title: item.title,
    artist,
    album,
    artworkUrl,
    playing,
    durationMs,
    positionMs: s.positionMs,
    playbackRate: s.playbackRate,
  });
}

/** The worker decides whether this finishes the title. */
function saveSpot(itemId: string, positionMs: number, { durationMs, playbackRate }: { durationMs: number; playbackRate: number }) {
  saveProgress(itemId, {
    position_ms: Math.floor(positionMs),
    percent_complete: Math.min(1, positionMs / durationMs),
    playback_rate: playbackRate,
    selected_audio_stream: null,
    selected_subtitle_stream: null,
    ebook_locator: null,
  });
}

/** How long before a song ends the next one is opened. */
const GET_READY_MS = 10_000;
/** A song that plays on for this long past its stated length was measured wrong. */
const OVERRUN_MS = 300;

/**
 * How long before a song's clock runs out the next player has to start to be heard right after it.
 * Measured. WebKit hands Web Audio the samples ahead of its clock and is slow to start another player.
 */
function startLeadMs(): number {
  if (!AudioNormalizer.canUseWebAudio()) return 50;
  return "WebKitPlaybackTargetAvailabilityEvent" in window ? 460 : 5;
}

/** The next song in the second player, waiting for the current one to run out. */
interface NextSong {
  item: AudioQueueItem;
  index: number;
  audio: HTMLAudioElement;
  playback: AbortController;
  timer?: number;
  started: boolean;
  opened?: { detail: MediaItemDetailDto; loudness: LoudnessDto | null; source: MediaPlayback; url: string };
}

function closeSong(song: NextSong) {
  window.clearTimeout(song.timer);
  song.opened = undefined;
  song.playback.abort();
  song.audio.pause();
  song.audio.muted = false;
  song.audio.removeAttribute("src");
  song.audio.load();
}

function once(audio: HTMLAudioElement, type: "timeupdate" | "seeked", signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    audio.addEventListener(type, () => resolve(), { once: true, signal });
    signal.addEventListener("abort", () => reject(signal.reason), { once: true });
  });
}

/** Plays the first moment unheard. WebKit takes 0.4 s to start a player that never played. */
async function warmUp(audio: HTMLAudioElement, signal: AbortSignal) {
  // Safari on a phone ignores the volume, and Web Audio can hear a muted player.
  audio.muted = true;
  AudioNormalizer.for(audio).apply(-Infinity);
  await Promise.all([once(audio, "timeupdate", signal), audio.play()]);
  audio.pause();
  const rewound = once(audio, "seeked", signal);
  audio.currentTime = 0;
  await rewound;
  audio.muted = false;
}

/**
 * Drives the `<audio>` elements from the audio store. One plays. The other opens the next song
 * shortly before the current one ends and takes over without a pause. It negotiates the playback session
 * (worker stream, direct S3, or direct encrypted S3 decrypted in the browser), loudness
 * normalization, play/pause, speed, seeks across multi-file audiobook chapters, the sleep timer
 * and progress sync. Returns the element's ref and handlers plus what the UI shows about it.
 */
export function usePlayerEngine({ videoActive }: { videoActive: boolean }) {
  const [openMediaPlayback] = useState(createMediaPlayback);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  // The element as state too, so hooks that attach listeners to it run once it exists.
  const [audioEl, setAudioEl] = useState<HTMLAudioElement | null>(null);
  const players = useRef<(HTMLAudioElement | null)[]>([null, null]);
  const [playerNodes] = useState(() => [0, 1].map((index) => (node: HTMLAudioElement | null) => {
    players.current[index] = node;
    if (!node || !audioRef.current) audioRef.current = node;
    setAudioEl(audioRef.current);
  }));
  const nextSong = useRef<NextSong | null>(null);
  const dropNextSong = useCallback(() => {
    if (nextSong.current) closeSong(nextSong.current);
    nextSong.current = null;
  }, []);
  const workerId = useAuthStore((s) => s.workerId);
  const signedIn = useAuthStore((s) => Boolean(s.accessToken));
  const {
    queue,
    currentIndex,
    isPlaying,
    positionMs,
    durationMs,
    playbackRate,
    skipSilence,
    sleepEndOfChapter,
    chapters,
    seekRequestMs,
    setPlaying,
    next,
    setPositionMs,
    setDurationMs,
    clearSeekRequest,
    setSleepEndOfChapter,
    setItemMetadata,
  } = useAudioStore();

  const currentItem = currentIndex >= 0 ? queue[currentIndex] ?? null : null;
  const isSpokenWord = Boolean(currentItem && SPOKEN_WORD_KINDS.has(currentItem.itemKind));
  const [deliveryLabel, setDeliveryLabel] = useState<string>("");
  const [measured, setMeasured] = useState<{ itemId: string; loudness: LoudnessDto | null } | null>(null);
  const measuredHere = measured?.itemId === currentItem?.id ? measured : null;
  const loudness = measuredHere?.loudness ?? null;
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [reconnecting, setReconnecting] = useState(false);
  const retry = useRef<(() => void) | null>(null);
  const seek = useRef<((positionMs: number) => void) | null>(null);
  const [skippingSilence, setSkippingSilence] = useState(false);
  const skipperRef = useRef<SilenceSkipper>(new SilenceSkipper());
  // The file the current session plays (an audiobook part even before one was picked).
  const sessionFileIdRef = useRef<string | null>(null);
  // The entry whose source the element holds; until the next one's is in, the element stays paused.
  const loadedItemRef = useRef<string | null>(null);
  const [sessionFileId, setSessionFileId] = useState<string | null>(null);
  const prefsQuery = usePlaybackPreferences(signedIn);
  const normalizationMode = (prefsQuery.data?.normalization ?? "track") as NormalizationMode;
  const gainDb = normalizationGainDb(loudness, normalizationMode);
  const activeChapter = useMemo(() => findActiveChapter(chapters, positionMs), [chapters, positionMs]);
  // AirPlay lives with the element, not the Now Playing sheet, so it survives the sheet closing
  // and follows the queue: each new item gets its own signed link while a WebKit target is on.
  const airplay = useAirPlay({ mediaEl: audioEl, itemId: currentItem?.id ?? null, mediaFileId: sessionFileId });
  const { sourceFor, releaseSource } = airplay;
  // An audiobook in several files is cast one file at a time.
  const partStartMs = chapters.length > 1 ? chapters.find((c) => c.media_file_id === sessionFileId)?.start_ms : undefined;
  /** The file ended, here or on a TV: go on with the next part or title. */
  const moveOn = (): AfterCast => {
    const playingFileId = sessionFileIdRef.current;
    if (!currentItem) return "stop";
    if (playingFileId && chapters.length > 1) {
      const idx = chapters.findIndex((c) => c.media_file_id === playingFileId);
      const nextCh = idx >= 0 ? chapters[idx + 1] : null;
      if (nextCh?.media_file_id) {
        if (sleepEndOfChapter) {
          setPlaying(false);
          setSleepEndOfChapter(false);
          return "stop";
        }
        useAudioStore.getState().requestSeekMs(nextCh.start_ms);
        return "next";
      }
    }
    if (!isSpokenWord) {
      next();
      const state = useAudioStore.getState();
      if (!state.isPlaying) return "stop";
      return state.queue[state.currentIndex] === currentItem ? "again" : "next";
    }
    const state = useAudioStore.getState();
    if (state.durationMs > 0) saveSpot(currentItem.id, state.durationMs, state);
    state.finish();
    return "stop";
  };
  /** Back to the start and quiet: the current song goes on after all, or was paused near its end. */
  const holdNextSong = useCallback(() => {
    const waiting = nextSong.current;
    if (!waiting) return;
    window.clearTimeout(waiting.timer);
    waiting.timer = undefined;
    if (!waiting.started) return;
    waiting.started = false;
    waiting.audio.pause();
    waiting.audio.currentTime = 0;
  }, []);

  const startNextSong = (waiting: NextSong) => {
    if (waiting.started || !waiting.opened || nextSong.current !== waiting) return;
    waiting.started = true;
    waiting.audio.play().catch(() => {
      // This player may not play by itself, so the song opens as usual in the other one.
      if (waiting.started && nextSong.current === waiting) closeSong(waiting);
    });
    waiting.timer = window.setTimeout(() => {
      if (nextSong.current !== waiting) return;
      holdNextSong();
      // Not by the clock again. The end of the song starts it.
      waiting.timer = 0;
    }, startLeadMs() + OVERRUN_MS);
  };

  const openNextSong = async () => {
    const { queue: items, upNext } = useAudioStore.getState();
    const index = upNext();
    const item = index === null || index === currentIndex ? undefined : items[index];
    const audio = players.current.find((player) => player && player !== audioRef.current);
    if (index === null || item?.itemKind !== "track" || !audio) return;
    const waiting: NextSong = { item, index, audio, playback: new AbortController(), started: false };
    nextSong.current = waiting;
    const { signal } = waiting.playback;
    try {
      const [detail, itemLoudness] = await Promise.all([
        itemDetail(item.id),
        extra(item.id, prismClient.getItemLoudness(item.id)),
      ]);
      signal.throwIfAborted();
      const source = await openMediaPlayback({
        item_id: item.id, media_file_id: detail.files[0]?.id ?? null, start_position_ms: null,
        audio_stream_index: null, subtitle_stream_index: null, capabilities: LISTEN_CAPABILITIES,
      }, { signal, owner: progressOwner(), player: "audio", onRenewalDenied: dropNextSong });
      signal.throwIfAborted();
      // A conversion takes one of the worker's few slots. It can wait until it is needed.
      if (source.session.delivery === "worker_hls") return closeSong(waiting);
      const url = source.kind === "session" ? prismClient.playerStreamUrl(source.session) : source.url;
      const normalizer = AudioNormalizer.for(audio);
      normalizer.prepareSource(url);
      audio.defaultPlaybackRate = audio.playbackRate = 1;
      audio.preload = "auto";
      audio.src = url;
      await warmUp(audio, signal);
      normalizer.apply(normalizationGainDb(itemLoudness, normalizationMode));
      waiting.opened = { detail, loudness: itemLoudness, source, url };
    } catch {
      // It opens as usual once it is due.
      if (nextSong.current === waiting) closeSong(waiting);
    }
  };

  /** Called as the current song plays: opens the next one, then starts it just in time. */
  const approachEnd = (audio: HTMLAudioElement) => {
    const leftMs = (mediaDurationMs(audio) ?? 0) - mediaPositionMs(audio);
    if (!isPlaying || !currentItem || currentItem.itemKind !== "track" || audio.paused || leftMs <= 0 || leftMs > GET_READY_MS
      || elsewhere || queueMoveStage(currentItem)) return;
    const waiting = nextSong.current;
    if (waiting && (waiting.index !== useAudioStore.getState().upNext() || waiting.item !== queue[waiting.index])) return dropNextSong();
    if (!waiting) return void openNextSong();
    if (waiting.opened && !waiting.started && waiting.timer === undefined && leftMs < 1000) {
      waiting.timer = window.setTimeout(() => startNextSong(waiting), leftMs / audio.playbackRate - startLeadMs());
    }
  };

  const casting = useCasting({
    itemId: currentItem?.id ?? null,
    mediaFileId: sessionFileId,
    mediaEl: audioEl,
    part: partStartMs === undefined ? null : { startMs: partStartMs, titleMs: durationMs },
    getLocalPositionMs: () => useAudioStore.getState().positionMs,
    onHandbackPositionMs: (ms) => useAudioStore.getState().requestSeekMs(ms),
    onEnded: moveOn,
    failed: errorMsg !== null,
    airplay,
  });
  const castActive = casting.castState.active;
  const elsewhere = videoActive || castActive || airplay.active;
  const castLatest = useLatest(casting);
  const castReady = castActive && !casting.castState.busy;
  const castPaused = casting.castState.paused;
  const castPositionMs = Math.round(casting.castState.positionSec * 1000) + (partStartMs ?? 0);
  const suspendLocal = videoActive && !airplay.webkitWireless && !castActive;
  const videoInFront = useLatest(videoActive);
  const reportPlayer = usePlayerPresence(!elsewhere);
  const ownsSession = !videoActive && currentItem !== null;
  const profile = prismClient.profileSignal;

  useLayoutEffect(() => {
    if (!videoActive) return listenForMobileCommands(profile);
  }, [videoActive, profile]);

  useLayoutEffect(() => {
    if (!ownsSession) return;
    const release = installMediaSessionHandlers(audioRemoteCommandTarget);
    return () => {
      release?.();
      publishMediaSession(null);
      void window.__PRISM_PLATFORM__?.clearNowPlaying?.().catch(() => {});
    };
  }, [ownsSession]);

  useLayoutEffect(() => {
    if (!suspendLocal) return;
    audioRef.current?.pause();
    if (isPlaying) setPlaying(false);
  }, [suspendLocal, isPlaying, setPlaying]);

  // Only this device's own player can hand over to a second one.
  useEffect(() => {
    if (elsewhere) dropNextSong();
  }, [elsewhere, dropNextSong]);

  useEffect(() => {
    // The song that waited in the other player is next: go on there.
    const waiting = nextSong.current;
    let ready = waiting?.item === currentItem && waiting?.index === currentIndex && !waiting.audio.error && waiting.opened;
    if (waiting && ready) {
      nextSong.current = null;
      window.clearTimeout(waiting.timer);
      audioRef.current = waiting.audio;
      setAudioEl(waiting.audio);
    } else {
      dropNextSong();
    }
    const audio = audioRef.current;
    if (!currentItem || !signedIn || !audio) return;
    const owner = progressOwner();
    let playback: AbortController | undefined;
    let detail: MediaItemDetailDto | undefined;
    let retryCaps: ClientCapabilitiesDto | null = null;
    let resumed: Resumed | undefined;
    if (!ready) setSessionFileId(null);

    const stopSource = () => {
      loadedItemRef.current = null;
      seek.current = null;
      retry.current = null;
      playback?.abort();
      releaseSource();
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
    };

    const loadAudio = async () => {
      const opened = ready;
      ready = undefined;
      if (playback) stopSource();
      playback = opened && waiting ? waiting.playback : new AbortController();
      const { signal } = playback;
      const fail = (message: string) => {
        if (signal.aborted) return;
        failQueueMove(currentItem, message);
        stopSource();
        retry.current = loadAudio;
        setPlaying(false);
        setReconnecting(false);
        setErrorMsg(message);
      };
      setErrorMsg(null);
      setReconnecting(false);
      setDeliveryLabel("");
      try {
        if (!detail) {
          const [item, itemLoudness, itemPrefs] = opened ? [opened.detail, opened.loudness, null] : await Promise.all([
            itemDetail(currentItem.id),
            extra(currentItem.id, prismClient.getItemLoudness(currentItem.id)),
            isSpokenWord ? extra(currentItem.id, prismClient.getItemPrefs(currentItem.id)) : null,
          ]);
          if (signal.aborted) return;
          detail = item;
          setMeasured({ itemId: currentItem.id, loudness: itemLoudness });
          const moveStage = queueMoveStage(currentItem);
          if (itemPrefs && !moveStage) {
            useAudioStore.getState().setPlaybackRate(itemPrefs.playback_rate ?? 1.0);
            useAudioStore.getState().setSkipSilence(itemPrefs.skip_silence);
          }
          setItemMetadata(item.chapters ?? [], item.track_meta?.lyrics_lrc ?? null, item.track_meta?.lyrics_source ?? null);
          if (item.summary.duration_ms) setDurationMs(item.summary.duration_ms);
        }
        const chs = detail.chapters ?? [];
        const moveStage = queueMoveStage(currentItem);
        const startMs = moveStage?.positionMs ?? useAudioStore.getState().positionMs;
        const chapter = moveStage?.mediaFileId
          ? chs.find((entry) => entry.media_file_id === moveStage.mediaFileId) ?? null
          : findActiveChapter(chs, startMs);
        const mediaFileId = moveStage?.mediaFileId ?? chapter?.media_file_id ?? detail.files[0]?.id ?? null;
        const baseMs = chapter?.media_file_id ? chapter.start_ms : 0;
        const offsetMs = Math.max(0, startMs - baseMs);
        const reopen = (fileMs: number) => {
          if (signal.aborted) return;
          setPositionMs(baseMs + fileMs);
          void loadAudio();
        };
        const resume = () => {
          const { positionMs } = useAudioStore.getState();
          if (signal.aborted || owner !== progressOwner() || resumedInVain(resumed, positionMs)) return false;
          resumed = { positionMs, at: Date.now() };
          void loadAudio();
          return true;
        };
        const unplayable = () => fail("Couldn't play this audio file. Press Play to retry.");
        seek.current = (targetMs) => {
          const target = findActiveChapter(chs, targetMs);
          if (!audio.readyState || (target?.media_file_id && target.media_file_id !== mediaFileId)) {
            void loadAudio();
          } else {
            seekMediaMs(audio, targetMs - baseMs);
          }
        };

        const source = opened ? opened.source : await openMediaPlayback({
          item_id: currentItem.id,
          media_file_id: mediaFileId,
          start_position_ms: offsetMs || null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: retryCaps ?? LISTEN_CAPABILITIES,
        }, {
          signal, owner, player: "audio",
          onRenewalDenied: (message) => fail(`${message} Press Play to retry.`),
        });
        if (signal.aborted) return;
        const sess = source.session;
        sessionFileIdRef.current = sess.media_file_id;
        setSessionFileId(sess.media_file_id);
        const normalizer = AudioNormalizer.for(audio);
        audio.defaultPlaybackRate = useAudioStore.getState().playbackRate;
        const file = detail.files.find((file) => file.id === sess.media_file_id);
        /** Asks for a conversion if this browser has no decoder for what it got. */
        const retryFormat = (rejectedCodec?: string) => {
          if (retryCaps || signal.aborted || owner !== progressOwner()) return false;
          const caps = file?.video_codec ? { ...LISTEN_CAPABILITIES, video_codecs: ["h264", "vp9"] } : LISTEN_CAPABILITIES;
          const alternative = typeof window.MediaSource?.isTypeSupported === "function"
            ? compatibleHlsRetry((type) => MediaSource.isTypeSupported(type), caps) : null;
          // A decoder can accept the format and still reject this file, e.g. short FLAC blocks.
          if (rejectedCodec && caps.audio_codecs.includes(rejectedCodec)) {
            const base = alternative ?? caps;
            retryCaps = { ...base, audio_codecs: base.audio_codecs.filter((codec) => codec !== rejectedCodec) };
          } else if (alternative) {
            retryCaps = alternative;
          } else return false;
          reopen(Math.max(0, useAudioStore.getState().positionMs - baseMs));
          return true;
        };
        if (sess.delivery === "worker_hls") {
          setDeliveryLabel("Worker HLS");
          await attachWorkerHls({
            media: audio, session: sess, positionMs: offsetMs, signal, reopen, retryFormat, resume,
            onOutage: setReconnecting,
            fail: (message) => fail(`${message} Press Play to retry.`),
            onNativeError: () => fail("Couldn't play this audio stream. Press Play to retry."),
          });
          if (signal.aborted) return;
        } else {
          const local = source.kind === "session"
            ? prismClient.playerStreamUrl(sess)
            : source.url;
          setDeliveryLabel(source.kind === "session" ? "Worker Stream" : sess.decryption ? "Direct Encrypted S3" : "Direct S3");
          const resolvedUrl = opened ? opened.url : await sourceFor(currentItem.id, sess.media_file_id, local);
          if (signal.aborted) return;
          if (!opened) normalizer.prepareSource(resolvedUrl);
          audio.addEventListener("error", () => {
            if (audio.error?.code === MediaError.MEDIA_ERR_DECODE && !file?.video_codec && file?.audio_codec) {
              retryFormat(file.audio_codec.toLowerCase());
            } else if (audio.error?.message.includes("NO_SUPPORTED_STREAMS")) retryFormat();
          }, { signal });
          if (source.kind === "session") {
            watchWorkerFile({
              media: audio, url: resolvedUrl, durationMs: sess.duration_ms ?? 0, signal, resume,
              onOutage: setReconnecting,
              fail: (message) => fail(`${message} Press Play to retry.`),
              onMediaError: unplayable,
            });
          } else if (source.kind === "local") {
            audio.addEventListener("error", () => {
              if (audio.error && audio.error.code !== MediaError.MEDIA_ERR_ABORTED && !resume()) unplayable();
            }, { once: true, signal });
          }
          if (!opened) {
            audio.src = resolvedUrl;
            audio.currentTime = offsetMs / 1000;
          }
        }
        loadedItemRef.current = currentItem.id;
        const activeEntry = () => {
          const state = useAudioStore.getState();
          if (signal.aborted || state.currentIndex !== currentIndex || state.queue[currentIndex] !== currentItem) {
            throw new Error("Queue changed");
          }
          return state;
        };
        reportPlayer({
          sessionId: sess.session_id, signal, owner, media: audio, baseMs,
          controls: {
            async play() {
              activeEntry();
              normalizer.resume();
              await audio.play();
              if (!audio.paused) activeEntry().setPlaying(true);
            },
            pause() {
              activeEntry().setPlaying(false);
              audio.pause();
            },
            seek: (positionMs) => activeEntry().requestSeekMs(positionMs),
            pausedQueue() {
              const state = useAudioStore.getState();
              if (signal.aborted || state.currentIndex !== currentIndex || state.queue[currentIndex] !== currentItem
                || state.isPlaying || !audio.paused || audio.seeking || audio.error
                || audio.readyState < audio.HAVE_CURRENT_DATA || state.queue.length === 0) {
                return null;
              }
              return {
                item_ids: state.queue.map((item) => item.id),
                current_index: state.currentIndex,
                shuffle: state.shuffle,
                repeat: state.repeat,
                rate_percent: Math.round(state.playbackRate * 100),
                skip_silence: state.skipSilence,
              };
            },
            release() {
              const state = activeEntry();
              const position = baseMs + mediaPositionMs(audio);
              if (state.isPlaying || !audio.paused || audio.seeking || audio.error
                || audio.readyState < audio.HAVE_CURRENT_DATA || !Number.isFinite(position)) {
                throw new Error("Queue changed");
              }
              state.stop();
              stopSource();
            },
            reportAccepted() {
              reportQueueMoveAccepted(currentItem, sess.session_id);
            },
            queue() {
              const state = useAudioStore.getState();
              if (state.queue.length < 2 || state.currentIndex !== currentIndex || state.queue[currentIndex] !== currentItem) return null;
              const canAdvance = currentIndex < state.queue.length - 1 || state.shuffle || state.repeat !== "off";
              return {
                previous: currentIndex > 0 || state.repeat === "all" ? state.prev : undefined,
                next: !canAdvance ? undefined : state.repeat !== "one" ? state.next : () => {
                  state.requestSeekMs(0);
                  state.setPlaying(true);
                },
              };
            },
          },
        });
        audio.playbackRate = useAudioStore.getState().playbackRate;
        if (source.kind === "direct") {
          const itemId = currentItem.id;
          keepLinkFresh({
            session: sess,
            signal,
            media: audio,
            onFailed: (message) => fail(`${message} Press Play to retry.`),
            reopen: resume,
            apply: async (renewed) => {
              const local = await source.renew(renewed);
              if (signal.aborted) return;
              const next = await sourceFor(itemId, sess.media_file_id, local);
              if (signal.aborted) return;
              normalizer.prepareSource(next);
              const state = useAudioStore.getState();
              swapMediaSource(audio, next, signal, {
                positionMs: Math.max(0, state.positionMs - baseMs),
                paused: !state.isPlaying,
                rate: state.playbackRate,
              });
            },
          });
        }
        const playing = useAudioStore.getState().isPlaying;
        if (playing && !castLatest.current.castState.active) {
          audio.play().catch(() => {
            // Autoplay may be blocked in headless environments until interaction
          });
        }
        if (!videoInFront.current) publishNowPlaying(currentItem, playing, detail.summary.duration_ms ?? currentItem.durationMs);
      } catch (err) {
        fail(err instanceof Error && err.message ? err.message : "Audio playback failed");
      }
    }

    void loadAudio();

    return stopSource;
  }, [currentItem, currentIndex, isSpokenWord, signedIn, workerId, sourceFor, releaseSource, setPlaying, dropNextSong,
    openMediaPlayback, reportPlayer, setPositionMs, setDurationMs, setItemMetadata, videoInFront, castLatest]);

  // ReplayGain / R128 normalization (Web Audio gain, or element volume on native loopback)
  useEffect(() => {
    const audio = audioRef.current;
    // Until this song's loudness is here, the next one's or the last one's gain would be a guess.
    if (audio && measuredHere) AudioNormalizer.for(audio).apply(gainDb);
  }, [gainDb, measuredHere]);

  // Sync play/pause state with <audio> element
  useEffect(() => {
    const audio = audioRef.current;
    if (!audio || !currentItem || videoActive || castActive) return;
    if (isPlaying) {
      // Resumed here, in the tap that started it; the load plays the element once its source is in.
      AudioNormalizer.for(audio).resume();
      // Safari lets a player start by itself only after a tap loaded it.
      if (!nextSong.current) players.current.find((player) => player !== audio)?.load();
      if (retry.current) {
        retry.current();
        return;
      }
      if (loadedItemRef.current !== currentItem.id) return;
      audio.play().catch(() => {});
    } else {
      audio.pause();
      holdNextSong();
    }
    publishNowPlaying(currentItem, isPlaying, currentItem.durationMs);
  }, [isPlaying, currentItem, videoActive, castActive, holdNextSong]);

  // While casting, the queue's controls work the TV and show where it is.
  useEffect(() => {
    if (castReady) setPlaying(!castPaused);
  }, [castReady, castPaused, setPlaying]);
  useEffect(() => {
    const { castState, toggleCastPlayPause } = castLatest.current;
    if (castState.active && !castState.busy && castState.paused === isPlaying) toggleCastPlayPause();
  }, [isPlaying, castLatest]);
  useEffect(() => {
    if (castReady) setPositionMs(castPositionMs);
  }, [castReady, castPositionMs, setPositionMs]);

  // Sync playbackRate with <audio> element (and reset skipper when base rate changes)
  useEffect(() => {
    const audio = audioRef.current;
    if (audio && !skipperRef.current.isSkipping) {
      audio.playbackRate = playbackRate;
    }
  }, [playbackRate]);

  // Spoken-word skip silence: polls RMS dB from AudioNormalizer's shared AnalyserNode and
  // accelerates playback across sustained pauses without clicks or stutter.
  useEffect(() => {
    const audio = audioRef.current;
    const skipper = skipperRef.current;
    if (!audio || !isPlaying || !skipSilence || !isSpokenWord) {
      skipper.reset();
      setSkippingSilence(false);
      if (audio) {
        audio.playbackRate = playbackRate;
        audio.dataset.skipSilenceActive = "false";
      }
      return;
    }
    const tickMs = 60;
    const id = window.setInterval(() => {
      const rmsDb = AudioNormalizer.for(audio).readRmsDb();
      if (rmsDb === null || rmsDb === undefined) return;
      const effectiveRate = skipper.step(rmsDb, tickMs, playbackRate, true);
      if (Math.abs(audio.playbackRate - effectiveRate) > 0.02) {
        audio.playbackRate = effectiveRate;
      }
      audio.dataset.skipSilenceActive = skipper.isSkipping ? "true" : "false";
      setSkippingSilence((prev) => (prev === skipper.isSkipping ? prev : skipper.isSkipping));
    }, tickMs);
    return () => {
      window.clearInterval(id);
      skipper.reset();
      setSkippingSilence(false);
      audio.playbackRate = playbackRate;
      audio.dataset.skipSilenceActive = "false";
    };
  }, [isPlaying, skipSilence, isSpokenWord, playbackRate]);

  // Apply explicit seek requests, including jumps across multi-file audiobook chapters
  useEffect(() => {
    if (seekRequestMs === null) return;
    const target = findActiveChapter(chapters, seekRequestMs);
    if (castReady && (!target?.media_file_id || target.media_file_id === sessionFileIdRef.current)) {
      castLatest.current.seekCastSec((seekRequestMs - (partStartMs ?? 0)) / 1000);
    } else {
      seek.current?.(seekRequestMs);
    }
    clearSeekRequest();
  }, [seekRequestMs, clearSeekRequest, castReady, castLatest, chapters, partStartMs]);

  // Sleep timer + periodic progress sync to Worker
  useEffect(() => {
    if (!currentItem) return;
    const timer = window.setInterval(() => {
      const state = useAudioStore.getState();
      if (state.sleepTimerEndAt && Date.now() >= state.sleepTimerEndAt) {
        state.setPlaying(false);
        state.setSleepTimerMinutes(null);
      }
      // Casting saves where the TV is.
      if (state.isPlaying && state.durationMs > 0 && !castLatest.current.castState.active) {
        saveSpot(currentItem.id, state.positionMs, state);
      }
    }, 5000);
    return () => window.clearInterval(timer);
  }, [currentItem, castLatest]);

  const audioProps: AudioHTMLAttributes<HTMLAudioElement> = {
    onPlay: (event) => {
      if (suspendLocal) event.currentTarget.pause();
    },
    onSeeked: () => {
      if (ownsSession && !castActive && loadedItemRef.current === currentItem.id) {
        publishNowPlaying(currentItem, isPlaying, currentItem.durationMs);
      }
    },
    onSeeking: holdNextSong,
    onTimeUpdate: (e) => {
      if (loadedItemRef.current !== currentItem?.id || e.currentTarget.error || !e.currentTarget.readyState || e.currentTarget.seeking) return;
      const fileMs = Math.floor(mediaPositionMs(e.currentTarget));
      const playingFileId = sessionFileIdRef.current;
      const ch = playingFileId ? chapters.find((c) => c.media_file_id === playingFileId) : null;
      const absMs = ch ? ch.start_ms + fileMs : fileMs;
      setPositionMs(absMs);
      approachEnd(e.currentTarget);
      if (sleepEndOfChapter && activeChapter && absMs >= activeChapter.end_ms - 300) {
        setPlaying(false);
        setSleepEndOfChapter(false);
      }
    },
    onLoadedMetadata: (e) => {
      const fileDuration = mediaDurationMs(e.currentTarget);
      if (fileDuration && durationMs === 0) setDurationMs(Math.floor(fileDuration));
    },
    onEnded: (event) => {
      if (loadedItemRef.current !== currentItem?.id) return;
      if (nextSong.current) startNextSong(nextSong.current);
      // Starts over by itself. Seeking to the start as well makes WebKit end again and again.
      if (moveOn() === "again") event.currentTarget.play().catch(() => {});
    },
  };

  return {
    audioRef,
    playerNodes,
    activePlayer: Math.max(0, players.current.indexOf(audioEl)),
    casting,
    audioProps,
    currentItem,
    isSpokenWord,
    skippingSilence,
    activeChapter,
    deliveryLabel: reconnecting ? "Reconnecting…" : deliveryLabel,
    reconnecting,
    errorMsg,
    loudness,
    gainDb,
    normalizationMode,
    preferences: prefsQuery.data,
  };
}

export type PlayerEngine = ReturnType<typeof usePlayerEngine>;
