import { useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  Moon,
  Pause,
  Play,
  Repeat,
  RotateCcw,
  RotateCw,
  ShieldCheck,
  Shuffle,
  SkipBack,
  SkipForward,
  X,
} from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { LoudnessDto } from "@prism/api-client";
import {
  cacheFileDecryptionKey,
  fetchAndDecryptDirectS3ToBlobUrl,
  findActiveChapter,
  findActiveLyricIndex,
  formatDurationMs,
  normalizationGainDb,
  parseLrcLyrics,
  type NormalizationMode,
} from "@prism/player";
import { Badge, Button, Card } from "@prism/ui";
import { AudioBookmarks } from "./AudioBookmarks";
import { useAudioStore } from "../lib/audioStore";
import { AudioNormalizer } from "../lib/normalizer";
import { prismClient, useAuthStore } from "../lib/store";

const SPEED_OPTIONS = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

const SPOKEN_WORD_KINDS = new Set(["audiobook", "podcast_episode", "audio_podcast", "podcast"]);

/** Lock-screen / OS media metadata for the current item (15s/30s skip for spoken word). */
function nowPlayingExtras(itemKind: string, fallbackDurationMs: number | null | undefined) {
  const s = useAudioStore.getState();
  return {
    durationMs: s.durationMs > 0 ? s.durationMs : fallbackDurationMs ?? null,
    positionMs: s.positionMs,
    playbackRate: s.playbackRate,
    spokenWord: SPOKEN_WORD_KINDS.has(itemKind),
  };
}

export function MiniPlayer() {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const { accessToken, workerId } = useAuthStore();
  const {
    queue,
    currentIndex,
    isPlaying,
    positionMs,
    durationMs,
    playbackRate,
    shuffle,
    repeat,
    sleepTimerEndAt,
    sleepEndOfChapter,
    expanded,
    chapters,
    lyricsLrc,
    activeChapterFileId,
    seekRequestMs,
    setPlaying,
    togglePlay,
    next,
    prev,
    setPositionMs,
    setDurationMs,
    requestSeekMs,
    clearSeekRequest,
    setPlaybackRate,
    toggleShuffle,
    cycleRepeat,
    setSleepTimerMinutes,
    setSleepEndOfChapter,
    setExpanded,
    setItemMetadata,
    setActiveChapterFileId,
    stop,
  } = useAudioStore();

  const currentItem = currentIndex >= 0 ? queue[currentIndex] ?? null : null;
  const [deliveryLabel, setDeliveryLabel] = useState<string>("");
  const [loudness, setLoudness] = useState<LoudnessDto | null>(null);
  const normalizerRef = useRef<AudioNormalizer | null>(null);
  const qc = useQueryClient();
  const prefsQuery = useQuery({
    queryKey: ["playback-preferences"],
    queryFn: () => prismClient.getPlaybackPreferences(),
    enabled: Boolean(accessToken),
  });
  const normalizationMode = (prefsQuery.data?.normalization ?? "track") as NormalizationMode;
  const gainDb = normalizationGainDb(loudness, normalizationMode);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const lrcLines = useMemo(
    () => (lyricsLrc ? parseLrcLyrics(lyricsLrc) : []),
    [lyricsLrc]
  );
  const activeLyricIdx = useMemo(
    () => findActiveLyricIndex(lrcLines, positionMs),
    [lrcLines, positionMs]
  );
  const activeChapter = useMemo(
    () => findActiveChapter(chapters, positionMs),
    [chapters, positionMs]
  );

  // Load detail + negotiate playback session whenever currentItem or activeChapterFileId changes
  useEffect(() => {
    if (!currentItem || !accessToken) return;
    let cancelled = false;
    let blobUrlToRevoke: string | null = null;

    async function loadAudio() {
      if (!currentItem) return;
      setErrorMsg(null);
      try {
        setLoudness(null);
        const [detail, itemLoudness] = await Promise.all([
          prismClient.getItemDetail(currentItem.id),
          prismClient.getItemLoudness(currentItem.id).catch(() => null),
        ]);
        if (cancelled) return;
        setLoudness(itemLoudness);
        const chs = detail.chapters ?? [];
        const lrc = detail.track_meta?.lyrics_lrc ?? null;
        setItemMetadata(chs, lrc);

        // Determine target media_file_id (supports multi-file folder audiobooks!)
        const initialChapter = findActiveChapter(chs, currentItem.startPositionMs ?? 0);
        const mediaFileId =
          activeChapterFileId ??
          initialChapter?.media_file_id ??
          detail.files[0]?.id ??
          null;

        const sess = await prismClient.createPlaybackSession({
          item_id: currentItem.id,
          media_file_id: mediaFileId,
          start_position_ms: currentItem.startPositionMs ?? null,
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

        let resolvedUrl: string;
        if (sess.delivery === "s3_direct") {
          setDeliveryLabel(sess.decryption ? "Direct Encrypted S3" : "Direct S3");
          if (sess.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, sess.decryption);
            const platform = window.__PRISM_PLATFORM__;
            if (platform?.resolveEncryptedStreamUrl) {
              resolvedUrl = await platform.resolveEncryptedStreamUrl(
                sess.stream_url,
                sess.decryption,
                "audio/mpeg"
              );
            } else {
              blobUrlToRevoke = await fetchAndDecryptDirectS3ToBlobUrl(
                sess.stream_url,
                sess.decryption,
                "audio/mpeg"
              );
              resolvedUrl = blobUrlToRevoke;
            }
          } else {
            resolvedUrl = sess.stream_url;
          }
        } else {
          setDeliveryLabel("Worker Stream");
          resolvedUrl = `${prismClient.absoluteUrl(sess.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
        }

        if (cancelled) return;
        const audio = audioRef.current;
        if (!audio) return;
        normalizerRef.current = AudioNormalizer.for(audio, normalizerRef.current);
        normalizerRef.current.prepareSource(resolvedUrl);
        audio.src = resolvedUrl;
        audio.playbackRate = useAudioStore.getState().playbackRate;
        const startOffsetMs =
          initialChapter && initialChapter.media_file_id
            ? Math.max(0, (currentItem.startPositionMs ?? 0) - initialChapter.start_ms)
            : currentItem.startPositionMs ?? 0;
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
        void window.__PRISM_PLATFORM__?.updateNowPlaying?.(
          currentItem.title,
          currentItem.authorOrArtist ?? null,
          true,
          nowPlayingExtras(currentItem.itemKind, detail.summary.duration_ms ?? currentItem.durationMs)
        );
      } catch (err) {
        if (!cancelled) {
          setErrorMsg(err instanceof Error ? err.message : "Audio playback failed");
        }
      }
    }

    void loadAudio();

    return () => {
      cancelled = true;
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
      normalizerRef.current?.resume();
      audio.play().catch(() => {});
    } else {
      audio.pause();
    }
    void window.__PRISM_PLATFORM__?.updateNowPlaying?.(
      currentItem.title,
      currentItem.authorOrArtist ?? null,
      isPlaying,
      nowPlayingExtras(currentItem.itemKind, currentItem.durationMs)
    );
  }, [isPlaying, currentItem]);

  // Sync playbackRate with <audio> element
  useEffect(() => {
    const audio = audioRef.current;
    if (audio) audio.playbackRate = playbackRate;
  }, [playbackRate]);

  // Apply explicit seek requests (including jumping across multi-file audiobook chapters!)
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
        void prismClient.updateProgress(currentItem.id, {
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

  if (!currentItem) return null;

  const coverUrl = currentItem.posterArtifactId
    ? prismClient.absoluteUrl(`/api/v1/artifacts/${currentItem.posterArtifactId}`)
    : null;
  const pct = durationMs > 0 ? Math.min(100, (positionMs / durationMs) * 100) : 0;

  return (
    <>
      <audio
        ref={audioRef}
        data-testid="prism-audio-element"
        onTimeUpdate={(e) => {
          const el = e.currentTarget;
          const fileMs = Math.floor(el.currentTime * 1000);
          const ch = activeChapterFileId
            ? chapters.find((c) => c.media_file_id === activeChapterFileId)
            : null;
          const absMs = ch ? ch.start_ms + fileMs : fileMs;
          setPositionMs(absMs);
          if (sleepEndOfChapter && activeChapter && absMs >= activeChapter.end_ms - 300) {
            setPlaying(false);
            setSleepEndOfChapter(false);
          }
        }}
        onLoadedMetadata={(e) => {
          const el = e.currentTarget;
          if (Number.isFinite(el.duration) && el.duration > 0 && durationMs === 0) {
            setDurationMs(Math.floor(el.duration * 1000));
          }
        }}
        onEnded={() => {
          // If multi-file audiobook has another chapter file, advance seamlessly!
          if (activeChapterFileId && chapters.length > 1) {
            const idx = chapters.findIndex((c) => c.media_file_id === activeChapterFileId);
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
        }}
      />

      {expanded && (
        <div
          className="fixed inset-x-0 z-30 bg-zinc-950/95 backdrop-blur-lg border-t border-zinc-800 overflow-y-auto p-4 md:p-6"
          style={{
            top: "calc(3.5rem + env(safe-area-inset-top))",
            bottom: "calc(5rem + var(--prism-bottom-bar, 0px))",
          }}
          data-testid="now-playing-sheet"
        >
          <div className="mx-auto max-w-5xl grid md:grid-cols-2 gap-6">
            <div className="space-y-4">
              <div className="flex items-center justify-between">
                <Badge variant="secondary">{currentItem.itemKind}</Badge>
                <Button size="sm" variant="ghost" onClick={() => setExpanded(false)}>
                  <ChevronDown className="h-4 w-4" /> Collapse
                </Button>
              </div>
              <div className="aspect-square max-w-xs mx-auto rounded-2xl overflow-hidden bg-zinc-900 border border-zinc-800 flex items-center justify-center">
                {coverUrl ? (
                  <img src={coverUrl} alt={currentItem.title} className="h-full w-full object-cover" />
                ) : (
                  <span className="text-4xl font-bold text-zinc-700">PRISM</span>
                )}
              </div>
              <div className="text-center space-y-1">
                <h2 className="text-xl font-bold">{currentItem.title}</h2>
                <p className="text-sm text-muted-foreground">
                  {currentItem.authorOrArtist ?? currentItem.subtitle ?? "Now Playing"}
                </p>
                {deliveryLabel && (
                  <Badge variant="outline" className="mt-1">
                    <ShieldCheck className="h-3 w-3 mr-1" />
                    {deliveryLabel}
                  </Badge>
                )}
              </div>

              {/* Speed & Sleep Timer Controls */}
              <div className="flex flex-wrap items-center justify-center gap-2 pt-2">
                <select
                  aria-label="Loudness normalization"
                  value={normalizationMode}
                  onChange={async (e) => {
                    const prefs = prefsQuery.data ?? {
                      auto_skip_intro: false,
                      auto_skip_credits: false,
                      normalization: "track",
                    };
                    const saved = await prismClient.setPlaybackPreferences({
                      ...prefs,
                      normalization: e.target.value,
                    });
                    qc.setQueryData(["playback-preferences"], saved);
                  }}
                  className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
                  data-testid="normalization-select"
                  title={loudness ? `${loudness.method === "r128" ? "EBU R128" : "ReplayGain"}: ${gainDb} dB` : "No loudness data"}
                >
                  <option value="track">Normalize: Track</option>
                  <option value="album">Normalize: Album</option>
                  <option value="off">Normalize: Off</option>
                </select>
                <select
                  aria-label="Playback Speed"
                  value={playbackRate}
                  onChange={(e) => setPlaybackRate(parseFloat(e.target.value))}
                  className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
                  data-testid="audio-speed-select"
                >
                  {SPEED_OPTIONS.map((sp) => (
                    <option key={sp} value={sp}>
                      {sp}x Speed
                    </option>
                  ))}
                </select>
                <Button
                  size="sm"
                  variant={sleepTimerEndAt ? "default" : "outline"}
                  onClick={() => setSleepTimerMinutes(sleepTimerEndAt ? null : 15)}
                  data-testid="sleep-timer-btn"
                >
                  <Moon className="h-3.5 w-3.5" />
                  {sleepTimerEndAt ? "Sleep: 15m On" : "Sleep 15m"}
                </Button>
                {chapters.length > 0 && (
                  <Button
                    size="sm"
                    variant={sleepEndOfChapter ? "default" : "outline"}
                    onClick={() => setSleepEndOfChapter(!sleepEndOfChapter)}
                  >
                    End of chapter
                  </Button>
                )}
              </div>
            </div>

            <div className="space-y-5">
              {(currentItem.itemKind === "audiobook" || currentItem.itemKind === "podcast_episode") && (
                <AudioBookmarks
                  itemId={currentItem.id}
                  title={currentItem.title}
                  author={currentItem.authorOrArtist}
                  positionMs={positionMs}
                  chapterTitle={activeChapter?.title ?? null}
                  onSeek={requestSeekMs}
                />
              )}
              {/* Chapters list */}
              {chapters.length > 0 && (
                <Card className="p-4 space-y-2 bg-zinc-900/60">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                    Chapters ({chapters.length})
                  </h3>
                  <div className="max-h-56 overflow-y-auto divide-y divide-border">
                    {chapters.map((ch) => (
                      <button
                        key={ch.id}
                        type="button"
                        onClick={() => requestSeekMs(ch.start_ms)}
                        className={`w-full flex items-center justify-between py-2 px-2 text-left text-sm rounded ${
                          activeChapter?.id === ch.id
                            ? "bg-tint-950/60 text-tint-200 font-medium"
                            : "hover:bg-zinc-800/60"
                        }`}
                      >
                        <span className="truncate">
                          {ch.chapter_index + 1}. {ch.title}
                        </span>
                        <span className="text-xs text-muted-foreground tabular-nums">
                          {formatDurationMs(ch.start_ms)}
                        </span>
                      </button>
                    ))}
                  </div>
                </Card>
              )}

              {/* Synced .lrc Lyrics Viewer */}
              {lrcLines.length > 0 && (
                <Card className="p-4 space-y-2 bg-zinc-900/60" data-testid="synced-lyrics-panel">
                  <h3 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                    Lyrics
                  </h3>
                  <div className="max-h-56 overflow-y-auto space-y-1.5">
                    {lrcLines.map((line, i) => (
                      <button
                        key={`${line.timeMs}-${i}`}
                        type="button"
                        onClick={() => requestSeekMs(line.timeMs)}
                        className={`block w-full text-left text-sm transition-colors ${
                          i === activeLyricIdx
                            ? "text-tint-300 font-semibold"
                            : "text-zinc-400 hover:text-zinc-200"
                        }`}
                      >
                        {line.text}
                      </button>
                    ))}
                  </div>
                </Card>
              )}
            </div>
          </div>
        </div>
      )}

      {/* Sits on top of the phone tab bar when there is one. */}
      <div
        className="fixed inset-x-0 z-40 border-t border-zinc-800 bg-zinc-950/95 backdrop-blur-md"
        style={{ bottom: "var(--prism-bottom-bar, 0px)" }}
        data-testid="mini-player"
      >
        <div className="h-1 w-full bg-zinc-800">
          <div className="h-full bg-tint-500 transition-all" style={{ width: `${pct}%` }} />
        </div>
        <div className="mx-auto max-w-7xl px-4 h-16 flex items-center justify-between gap-4">
          <div className="flex items-center gap-3 min-w-0 flex-1">
            {coverUrl && (
              <img src={coverUrl} alt="" className="h-10 w-10 rounded object-cover shrink-0" />
            )}
            <div className="min-w-0">
              <div className="text-sm font-medium truncate" data-testid="mini-player-title">
                {currentItem.title}
              </div>
              <div className="text-xs text-muted-foreground truncate">
                {errorMsg ??
                  activeChapter?.title ??
                  currentItem.authorOrArtist ??
                  deliveryLabel}
              </div>
            </div>
          </div>

          <div className="flex items-center gap-1 shrink-0">
            <Button
              size="icon"
              variant={shuffle ? "secondary" : "ghost"}
              className="h-8 w-8 hidden sm:inline-flex"
              onClick={toggleShuffle}
              title="Shuffle"
            >
              <Shuffle className="h-3.5 w-3.5" />
            </Button>
            <Button
              size="icon"
              variant="ghost"
              className="h-8 w-8"
              onClick={() => requestSeekMs(Math.max(0, positionMs - 15_000))}
              title="Back 15s"
            >
              <RotateCcw className="h-3.5 w-3.5" />
            </Button>
            <Button size="icon" variant="ghost" className="h-8 w-8" onClick={prev} title="Previous">
              <SkipBack className="h-4 w-4" />
            </Button>
            <Button
              size="icon"
              variant="default"
              className="h-9 w-9 rounded-full"
              onClick={togglePlay}
              data-testid="mini-player-toggle"
            >
              {isPlaying ? (
                <Pause className="h-4 w-4 fill-current" />
              ) : (
                <Play className="h-4 w-4 fill-current ml-0.5" />
              )}
            </Button>
            <Button size="icon" variant="ghost" className="h-8 w-8" onClick={next} title="Next">
              <SkipForward className="h-4 w-4" />
            </Button>
            <Button
              size="icon"
              variant="ghost"
              className="h-8 w-8"
              onClick={() => requestSeekMs(positionMs + 30_000)}
              title="Forward 30s"
            >
              <RotateCw className="h-3.5 w-3.5" />
            </Button>
            <Button
              size="icon"
              variant={repeat !== "off" ? "secondary" : "ghost"}
              className="h-8 w-8 hidden sm:inline-flex"
              onClick={cycleRepeat}
              title={`Repeat: ${repeat}`}
            >
              <Repeat className="h-3.5 w-3.5" />
            </Button>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            <span className="text-xs text-muted-foreground tabular-nums hidden md:inline">
              {formatDurationMs(positionMs)} / {formatDurationMs(durationMs)}
            </span>
            <Button
              size="icon"
              variant="ghost"
              className="h-8 w-8"
              onClick={() => setExpanded(!expanded)}
              title="Now playing"
              data-testid="mini-player-expand"
            >
              {expanded ? <ChevronDown className="h-4 w-4" /> : <ChevronUp className="h-4 w-4" />}
            </Button>
            <Button size="icon" variant="ghost" className="h-8 w-8" onClick={stop} title="Stop">
              <X className="h-4 w-4" />
            </Button>
          </div>
        </div>
      </div>
    </>
  );
}
