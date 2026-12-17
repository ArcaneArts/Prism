import { useCallback, useEffect, useMemo, useRef, useState, type AudioHTMLAttributes } from "react";
import type { LoudnessDto } from "@prism/api-client";
import {
  SilenceSkipper,
  cacheFileDecryptionKey,
  fetchAndDecryptDirectS3ToBlobUrl,
  findActiveChapter,
  normalizationGainDb,
  type NormalizationMode,
} from "@prism/player";
import type { AudioQueueItem } from "@prism/player";
import { startOf, useAudioStore } from "../../../lib/audioStore";
import { publishMediaSession } from "../../../lib/mediaSession";
import { useAirPlay } from "../../cast/useAirPlay";
import { AudioNormalizer } from "../../../lib/normalizer";
import { usePlaybackPreferences } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { saveProgress } from "../../../lib/progressSync";
import { swapMediaSource, useLinkRenewal, type RenewableLink } from "../../../lib/linkRenewal";

const SPOKEN_WORD_KINDS = new Set(["audiobook", "podcast_episode", "audio_podcast", "podcast"]);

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
  });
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

/**
 * Drives the single `<audio>` element from the audio store: negotiates the playback session
 * (worker stream, direct S3, or direct encrypted S3 decrypted in the browser), loudness
 * normalization, play/pause, speed, seeks across multi-file audiobook chapters, the sleep timer
 * and progress sync. Returns the element's ref and handlers plus what the UI shows about it.
 */
export function usePlayerEngine() {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  // The element as state too, so hooks that attach listeners to it run once it exists.
  const [audioEl, setAudioEl] = useState<HTMLAudioElement | null>(null);
  const setAudioNode = useCallback((node: HTMLAudioElement | null) => {
    audioRef.current = node;
    setAudioEl(node);
  }, []);
  const { accessToken, workerId } = useAuthStore();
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
    activeChapterFileId,
    seekRequestMs,
    setPlaying,
    next,
    setPositionMs,
    setDurationMs,
    clearSeekRequest,
    setSleepEndOfChapter,
    setItemMetadata,
    setActiveChapterFileId,
  } = useAudioStore();

  const currentItem = currentIndex >= 0 ? queue[currentIndex] ?? null : null;
  const isSpokenWord = Boolean(currentItem && SPOKEN_WORD_KINDS.has(currentItem.itemKind));
  const [deliveryLabel, setDeliveryLabel] = useState<string>("");
  const [loudness, setLoudness] = useState<LoudnessDto | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [skippingSilence, setSkippingSilence] = useState(false);
  const normalizerRef = useRef<AudioNormalizer | null>(null);
  const skipperRef = useRef<SilenceSkipper>(new SilenceSkipper());
  // The file the current session plays (an audiobook part even before one was picked).
  const sessionFileIdRef = useRef<string | null>(null);
  // The entry whose source the element holds; until the next one's is in, the element stays paused.
  const loadedItemRef = useRef<string | null>(null);
  const [sessionFileId, setSessionFileId] = useState<string | null>(null);
  const prefsQuery = usePlaybackPreferences(Boolean(accessToken));
  const normalizationMode = (prefsQuery.data?.normalization ?? "track") as NormalizationMode;
  const gainDb = normalizationGainDb(loudness, normalizationMode);
  const activeChapter = useMemo(() => findActiveChapter(chapters, positionMs), [chapters, positionMs]);
  // AirPlay lives with the element, not the Now Playing sheet, so it survives the sheet closing
  // and follows the queue: each new item gets its own signed link while a WebKit target is on.
  const airplay = useAirPlay({ mediaEl: audioEl, itemId: currentItem?.id ?? null, mediaFileId: sessionFileId });
  const airplaySourceRef = useRef(airplay.sourceFor);
  airplaySourceRef.current = airplay.sourceFor;
  // An S3-direct link, renewed before it expires (and before playing on after a long pause).
  const [renewable, setRenewable] = useState<RenewableLink | null>(null);
  useLinkRenewal(renewable, audioEl, (message) => setErrorMsg(`Couldn't renew the stream link: ${message}`));

  // Load detail + negotiate playback session whenever currentItem or activeChapterFileId changes
  useEffect(() => {
    if (!currentItem) loadedItemRef.current = null;
    if (!currentItem || !accessToken) return;
    if (loadedItemRef.current !== currentItem.id) {
      // A new entry: the last one's source (maybe ended, which play() would restart) stays quiet
      // while this one's session is set up.
      audioRef.current?.pause();
      loadedItemRef.current = null;
    }
    let cancelled = false;
    let blobUrlToRevoke: string | null = null;

    async function loadAudio() {
      if (!currentItem) return;
      setErrorMsg(null);
      setDeliveryLabel("");
      try {
        setLoudness(null);
        const spoken = SPOKEN_WORD_KINDS.has(currentItem.itemKind);
        const [detail, itemLoudness, itemPrefs] = await Promise.all([
          prismClient.getItemDetail(currentItem.id),
          prismClient.getItemLoudness(currentItem.id).catch(() => null),
          spoken ? prismClient.getItemPrefs(currentItem.id).catch(() => null) : Promise.resolve(null),
        ]);
        if (cancelled) return;
        setLoudness(itemLoudness);
        if (spoken && itemPrefs) {
          useAudioStore.getState().setPlaybackRate(itemPrefs.playback_rate ?? 1.0);
          useAudioStore.getState().setSkipSilence(itemPrefs.skip_silence);
        }
        const chs = detail.chapters ?? [];
        const lrc = detail.track_meta?.lyrics_lrc ?? null;
        setItemMetadata(chs, lrc, detail.track_meta?.lyrics_source ?? null);

        // Where this entry starts: the spot saved before a relaunch, else its own start.
        const resumeAt = useAudioStore.getState().resumeAtMs;
        if (resumeAt !== null) useAudioStore.setState({ resumeAtMs: null });
        const startMs = resumeAt ?? startOf(currentItem);
        // Multi-file folder audiobooks play one file per chapter.
        const initialChapter = findActiveChapter(chs, startMs);
        const mediaFileId = activeChapterFileId ?? initialChapter?.media_file_id ?? detail.files[0]?.id ?? null;

        const sess = await prismClient.createPlaybackSession({
          item_id: currentItem.id,
          media_file_id: mediaFileId,
          start_position_ms: startMs || null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: {
            video_codecs: ["h264"],
            audio_codecs: ["mp3", "aac", "flac", "opus", "vorbis", "pcm"],
            containers: ["mp3", "flac", "mp4", "m4a", "m4b", "opus", "ogg", "wav", "webm"],
            supports_s3_direct_decrypt: true,
            max_bitrate_bps: null,
          },
        });
        if (cancelled) return;
        sessionFileIdRef.current = sess.media_file_id;
        setSessionFileId(sess.media_file_id);

        let resolvedUrl: string;
        // How a renewed S3 link becomes a playable URL (none when the file was decrypted up front).
        let renewedUrl: ((stream: string, decryption: typeof sess.decryption) => Promise<string>) | null = null;
        if (sess.delivery === "s3_direct") {
          setDeliveryLabel(sess.decryption ? "Direct Encrypted S3" : "Direct S3");
          if (sess.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, sess.decryption);
            const platform = window.__PRISM_PLATFORM__;
            const resolveLocal = platform?.resolveEncryptedStreamUrl;
            if (resolveLocal) {
              resolvedUrl = await resolveLocal(sess.stream_url, sess.decryption, "audio/mpeg");
              const firstDecryption = sess.decryption;
              renewedUrl = (stream, decryption) => resolveLocal(stream, decryption ?? firstDecryption, "audio/mpeg");
            } else {
              blobUrlToRevoke = await fetchAndDecryptDirectS3ToBlobUrl(sess.stream_url, sess.decryption, "audio/mpeg");
              resolvedUrl = blobUrlToRevoke;
            }
          } else {
            resolvedUrl = sess.stream_url;
            renewedUrl = async (stream) => stream;
          }
        } else {
          setDeliveryLabel("Worker Stream");
          resolvedUrl = `${prismClient.absoluteUrl(sess.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
        }

        resolvedUrl = await airplaySourceRef.current(currentItem.id, sess.media_file_id, resolvedUrl);
        if (cancelled) return;
        const audio = audioRef.current;
        if (!audio) return;
        normalizerRef.current = AudioNormalizer.for(audio, normalizerRef.current);
        normalizerRef.current.prepareSource(resolvedUrl);
        audio.src = resolvedUrl;
        loadedItemRef.current = currentItem.id;
        audio.playbackRate = useAudioStore.getState().playbackRate;
        const toUrl = renewedUrl;
        const playing = currentItem;
        setRenewable(
          toUrl
            ? {
                sessionId: sess.session_id,
                expiresAt: sess.expires_at ?? null,
                apply: async (renewed) => {
                  const next = await airplaySourceRef.current(
                    playing.id,
                    sess.media_file_id,
                    await toUrl(renewed.stream_url, renewed.decryption),
                  );
                  normalizerRef.current?.prepareSource(next);
                  await swapMediaSource(audio, next);
                },
              }
            : null,
        );
        const startOffsetMs =
          initialChapter && initialChapter.media_file_id
            ? Math.max(0, startMs - initialChapter.start_ms)
            : startMs;
        if (startOffsetMs > 0) {
          audio.currentTime = startOffsetMs / 1000;
        }
        if (detail.summary.duration_ms) {
          setDurationMs(detail.summary.duration_ms);
        }
        if (useAudioStore.getState().isPlaying) {
          audio.play().catch(() => {
            // Autoplay may be blocked in headless environments until interaction
          });
        }
        publishNowPlaying(currentItem, true, detail.summary.duration_ms ?? currentItem.durationMs);
      } catch (err) {
        if (!cancelled) {
          setErrorMsg(err instanceof Error ? err.message : "Audio playback failed");
        }
      }
    }

    void loadAudio();

    return () => {
      cancelled = true;
      setRenewable(null);
      if (blobUrlToRevoke) URL.revokeObjectURL(blobUrlToRevoke);
    };
  }, [currentItem?.id, activeChapterFileId, accessToken, workerId]);

  // ReplayGain / R128 normalization (Web Audio gain, or element volume on native loopback)
  useEffect(() => {
    const audio = audioRef.current;
    if (!audio || !currentItem) return;
    normalizerRef.current = AudioNormalizer.for(audio, normalizerRef.current);
    normalizerRef.current.apply(gainDb);
  }, [gainDb, currentItem]);

  // Sync play/pause state with <audio> element
  useEffect(() => {
    const audio = audioRef.current;
    if (!audio || !currentItem) return;
    if (isPlaying) {
      // Resumed here, in the tap that started it; the load plays the element once its source is in.
      normalizerRef.current?.resume();
      if (loadedItemRef.current !== currentItem.id) return;
      audio.play().catch(() => {});
    } else {
      audio.pause();
    }
    publishNowPlaying(currentItem, isPlaying, currentItem.durationMs);
  }, [isPlaying, currentItem]);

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
      const rmsDb = normalizerRef.current?.readRmsDb();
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
    const audio = audioRef.current;
    const ch = findActiveChapter(chapters, seekRequestMs);
    if (ch && ch.media_file_id && ch.media_file_id !== activeChapterFileId) {
      setActiveChapterFileId(ch.media_file_id);
      if (audio) {
        audio.currentTime = Math.max(0, seekRequestMs - ch.start_ms) / 1000;
      }
    } else if (audio) {
      const baseMs = ch && ch.media_file_id ? ch.start_ms : 0;
      audio.currentTime = Math.max(0, seekRequestMs - baseMs) / 1000;
    }
    clearSeekRequest();
  }, [seekRequestMs, chapters, activeChapterFileId, setActiveChapterFileId, clearSeekRequest]);

  // Sleep timer + periodic progress sync to Worker
  useEffect(() => {
    if (!currentItem) return;
    const timer = window.setInterval(() => {
      const state = useAudioStore.getState();
      if (state.sleepTimerEndAt && Date.now() >= state.sleepTimerEndAt) {
        state.setPlaying(false);
        state.setSleepTimerMinutes(null);
      }
      if (state.isPlaying && state.durationMs > 0) {
        const pct = Math.min(1, state.positionMs / state.durationMs);
        saveProgress(currentItem.id, {
          position_ms: Math.floor(state.positionMs),
          percent_complete: pct,
          playback_rate: state.playbackRate,
          completed: pct >= 0.95,
          selected_audio_stream: null,
          selected_subtitle_stream: null,
          ebook_locator: null,
        });
      }
    }, 5000);
    return () => window.clearInterval(timer);
  }, [currentItem]);

  const audioProps: AudioHTMLAttributes<HTMLAudioElement> = {
    onTimeUpdate: (e) => {
      const fileMs = Math.floor(e.currentTarget.currentTime * 1000);
      const playingFileId = activeChapterFileId ?? sessionFileIdRef.current;
      const ch = playingFileId ? chapters.find((c) => c.media_file_id === playingFileId) : null;
      const absMs = ch ? ch.start_ms + fileMs : fileMs;
      setPositionMs(absMs);
      if (sleepEndOfChapter && activeChapter && absMs >= activeChapter.end_ms - 300) {
        setPlaying(false);
        setSleepEndOfChapter(false);
      }
    },
    onLoadedMetadata: (e) => {
      const el = e.currentTarget;
      if (Number.isFinite(el.duration) && el.duration > 0 && durationMs === 0) {
        setDurationMs(Math.floor(el.duration * 1000));
      }
    },
    onEnded: () => {
      // A multi-file audiobook moves on to the next chapter's file.
      const playingFileId = activeChapterFileId ?? sessionFileIdRef.current;
      if (playingFileId && chapters.length > 1) {
        const idx = chapters.findIndex((c) => c.media_file_id === playingFileId);
        const nextCh = idx >= 0 ? chapters[idx + 1] : null;
        if (nextCh?.media_file_id) {
          if (sleepEndOfChapter) {
            setPlaying(false);
            setSleepEndOfChapter(false);
            return;
          }
          setActiveChapterFileId(nextCh.media_file_id);
          return;
        }
      }
      next();
    },
  };

  return {
    audioRef,
    audioEl,
    setAudioNode,
    airplay,
    audioProps,
    currentItem,
    isSpokenWord,
    skippingSilence,
    sessionFileId,
    activeChapter,
    deliveryLabel,
    errorMsg,
    loudness,
    gainDb,
    normalizationMode,
    preferences: prefsQuery.data,
  };
}

export type PlayerEngine = ReturnType<typeof usePlayerEngine>;
