import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type Hls from "hls.js";
import { Headphones, ShieldCheck, Users, X } from "lucide-react";
import type { ClientCapabilitiesDto, PlaybackSessionResponse, WatchPartyRoomDto } from "@prism/api-client";
import {
  HTML5_CAPABILITIES,
  MPV_CAPABILITIES,
  compatibleHlsRetry,
  findNextEpisode,
  startMpvEngine,
  type PlayerEngine,
} from "@prism/player";
import { Badge, Button, Sheet, toast, type ScrubMark } from "@prism/ui";
import { useAudioStore } from "../lib/audioStore";
import { usePlayerEnginePref } from "../lib/playerEnginePref";
import { useItemChildren, useItemDetail } from "../lib/queries";
import { prismClient, useAuthStore } from "../lib/store";
import { useWatchParty } from "../lib/useWatchParty";
import { WatchPartyPanel } from "./WatchPartyPanel";
import { AutoSkipToggles, SkipMarkerOverlay, usePlaybackPreferences } from "./SkipMarkerOverlay";
import { CastActiveBar, CastButtons, useAirPlay, useCasting } from "../features/cast";
import { useVideoMediaSession } from "../features/cast/useVideoMediaSession";
import { MpvFallbackNotice, MpvStage } from "./MpvStage";
import { TrickplayScrubBar, useTrickplayCues } from "./TrickplayPreview";
import { UpNextOverlay } from "./UpNextOverlay";
import { VideoTrackControls } from "./VideoTrackControls";
import { useServerEvent } from "../lib/serverEvents";
import { progressOwner, saveProgress } from "../lib/progressSync";
import { createMediaPlayback } from "../lib/mediaPlayback";
import { keepLinkFresh, swapMediaSource } from "../lib/linkRenewal";

interface PlaybackSelection {
  fileId: string | null;
  audioIndex: number | null;
  positionMs: number;
  paused: boolean;
  rate: number;
  retryCaps?: ClientCapabilitiesDto;
}

type PlaybackDetails = Pick<PlaybackSessionResponse,
  "media_file_id" | "delivery" | "decision_reason" | "markers" | "subtitles"
> & { encrypted: boolean };

function streamFailure(status?: number) {
  switch (status) {
    case 401: return "Your sign-in expired. Retry or sign in again.";
    case 403: return "You no longer have access to this stream.";
    case 404:
    case 410: return "This stream ended. Retry to open a new stream from the same spot.";
    default: return null;
  }
}

interface VideoPlayerModalProps {
  itemId: string;
  title: string;
  startPositionMs?: number;
  /** Open paused at the start position (the app reopening what was playing when it closed). */
  startPaused?: boolean;
  /** Open the player already inside this Watch Party room (joined via invite code). */
  party?: WatchPartyRoomDto | null;
  onPlayNext?: (next: { id: string; title: string; startPositionMs?: number }) => void;
  onClose: () => void;
}

export function VideoPlayerModal({
  itemId,
  title,
  startPositionMs = 0,
  startPaused = false,
  party = null,
  onPlayNext,
  onClose,
}: VideoPlayerModalProps) {
  const [openMediaPlayback] = useState(createMediaPlayback);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const [videoEl, setVideoEl] = useState<HTMLVideoElement | null>(null);
  const setVideoNode = useCallback((node: HTMLVideoElement | null) => {
    videoRef.current = node;
    setVideoEl(node);
  }, []);
  // The room's media file is fixed for the session; changing parties later never re-negotiates.
  const initialPartyRef = useRef(party);
  const [partyRoom, setPartyRoom] = useState<WatchPartyRoomDto | null>(party);
  const [partyBusy, setPartyBusy] = useState(false);
  const watchParty = useWatchParty(partyRoom, videoEl);
  const { accessToken, workerId } = useAuthStore();
  const [session, setSession] = useState<PlaybackDetails | null>(null);
  // The header says Paused rather than Playing while the browser's player is paused.
  const [paused, setPaused] = useState(startPaused);
  const [statusMsg, setStatusMsg] = useState("Negotiating playback session...");
  const [error, setError] = useState<string | null>(null);
  const [workerRetry, setWorkerRetry] = useState<PlaybackSelection | null>(null);
  const { prefs, update: updatePrefs } = usePlaybackPreferences();
  // Multi-version items (1080p / 4K / editions): switching re-negotiates at the current position.
  const [selection, setSelection] = useState<PlaybackSelection>({
    fileId: party?.media_file_id ?? null,
    audioIndex: null,
    positionMs: party ? 0 : startPositionMs,
    paused: startPaused || Boolean(party),
    rate: 1,
  });
  const detailQuery = useItemDetail(itemId);
  const trickplayCues = useTrickplayCues(
    detailQuery.data?.trickplay_vtt_artifact_id,
    detailQuery.data?.trickplay_sprite_artifact_id,
  );
  // Up Next episode resolution (same season, then episode 1 of the next season).
  const isEpisode = detailQuery.data?.summary.item_kind === "episode";
  const seasonId = isEpisode ? (detailQuery.data?.summary.parent_id ?? null) : null;
  const seasonEpisodes = useItemChildren(seasonId).data ?? [];
  const seasonDetail = useItemDetail(seasonId).data;
  const showId = seasonDetail?.summary.parent_id ?? null;
  const showSeasons = useItemChildren(showId).data ?? [];
  const nextSeasonId = useMemo(() => {
    if (!seasonId || showSeasons.length < 2) return null;
    const sorted = [...showSeasons].sort((a, b) => (a.season_number ?? 0) - (b.season_number ?? 0));
    const idx = sorted.findIndex((s) => s.id === seasonId);
    return idx >= 0 ? (sorted[idx + 1]?.id ?? null) : null;
  }, [seasonId, showSeasons]);
  const nextSeasonEpisodes = useItemChildren(nextSeasonId).data ?? [];
  const nextEpisode = useMemo(
    () => (isEpisode ? findNextEpisode(itemId, seasonEpisodes, nextSeasonEpisodes) : null),
    [isEpisode, itemId, seasonEpisodes, nextSeasonEpisodes],
  );
  const [upNextActive, setUpNextActive] = useState(false);
  const [upNextDismissed, setUpNextDismissed] = useState(false);
  useEffect(() => {
    setUpNextActive(false);
    setUpNextDismissed(false);
  }, [itemId]);
  // Desktop only: libmpv plays HEVC / MKV / AV1 as they are. A failed load shows its error and
  // the effect below renegotiates for HTML5.
  const enginePref = usePlayerEnginePref();
  const mpvBridge = typeof window === "undefined" ? undefined : window.__PRISM_PLATFORM__?.mpv;
  const [mpvError, setMpvError] = useState<string | null>(null);
  const [mpvNoticeOpen, setMpvNoticeOpen] = useState(true);
  const wantMpv = enginePref === "mpv" && Boolean(mpvBridge) && !initialPartyRef.current && mpvError === null;
  const [mpvEngine, setMpvEngine] = useState<PlayerEngine | null>(null);
  const mpvEngineRef = useRef<PlayerEngine | null>(null);
  mpvEngineRef.current = mpvEngine;
  const mpvClockRef = useRef({ positionMs: 0, durationMs: 0 });
  const currentMs = () => {
    if (mpvEngineRef.current) return mpvClockRef.current.positionMs;
    const video = videoRef.current;
    if (video && video.readyState >= 1) return Math.floor(video.currentTime * 1000);
    return workerRetry?.positionMs ?? selection.positionMs;
  };
  const castSource = {
    itemId,
    mediaFileId: selection.fileId ?? session?.media_file_id ?? null,
    audioStreamIndex: selection.audioIndex,
    mediaEl: videoEl,
  };
  const airplay = useAirPlay({
    ...castSource,
    fallback: workerRetry ?? selection,
    onHandback: (point) => setWorkerRetry((retry) => retry && { ...retry, ...point }),
  });
  const casting = useCasting({
    ...castSource,
    airplay,
    getLocalPositionMs: () => currentMs(),
    onHandbackPositionMs: (posMs) => {
      setWorkerRetry((retry) => retry && { ...retry, positionMs: posMs });
      if (videoRef.current) videoRef.current.currentTime = posMs / 1000;
    },
  });
  const { releaseAirPlaySource } = casting;
  const posterId = detailQuery.data?.summary.poster_artifact_id ?? null;
  useVideoMediaSession(mpvEngine ? null : videoEl, {
    title,
    subtitle: detailQuery.data?.summary.subtitle ?? null,
    artworkUrl: posterId ? prismClient.absoluteUrl(`/api/v1/artifacts/${posterId}`) : null,
  });
  const castingActiveRef = useRef(false);
  castingActiveRef.current = casting.castState.active;
  const versions = (detailQuery.data?.files ?? []).filter((f) => f.role === "primary" || f.role === "version");
  const selectTrack = (fileId: string | null, audioIndex: number | null) => {
    const video = videoRef.current;
    const loaded = mpvEngine || (video && video.readyState >= 1);
    setSelection({
      fileId,
      audioIndex,
      positionMs: currentMs(),
      paused: loaded ? (video?.paused ?? paused) : selection.paused,
      rate: loaded ? (video?.playbackRate ?? 1) : selection.rate,
      retryCaps: fileId === selection.fileId ? selection.retryCaps : undefined,
    });
    setWorkerRetry(null);
    setSession(null);
    setError(null);
    setStatusMsg("Loading…");
  };

  useEffect(() => {
    if (error) return;
    setWorkerRetry(null);
    let cancelled = false;
    let failed = false;
    let hls: Hls | null = null;
    const playback = new AbortController();
    let streamStartMs = 0;
    let generatedEndMs = Infinity;
    let knownDurationMs: number | null = null;
    let mpv: PlayerEngine | null = null;
    const useMpv = wantMpv && mpvBridge !== undefined;

    const effectiveStartMs = selection.positionMs;
    const owner = progressOwner();
    let element: HTMLVideoElement | null = null;
    let resume = selection;
    let directS3 = false;
    const rememberFrame = () => {
      if (!element || element.error || element.readyState < 2 || element.seeking || failed || cancelled) return;
      resume = {
        ...resume,
        positionMs: Math.round(element.currentTime * 1000),
        paused: element.paused,
        rate: element.playbackRate,
      };
    };
    const frameEvents = ["timeupdate", "seeked", "playing", "pause", "ratechange"];
    const fail = (message: string) => {
      if (failed || cancelled) return;
      rememberFrame();
      failed = true;
      setWorkerRetry(null);
      setSelection(resume);
      setError(message || "Playback failed.");
      setStatusMsg("Playback stopped");
    };
    const renewalFailed = (message: string) => fail(`Couldn't renew the stream link: ${message}`);
    const retryFormat = () => {
      if (cancelled || failed || selection.retryCaps || owner !== progressOwner()) return false;
      if (typeof window.MediaSource?.isTypeSupported !== "function") return false;
      const retryCaps = compatibleHlsRetry((type) => MediaSource.isTypeSupported(type));
      if (!retryCaps) return false;
      failed = true;
      const retry = { ...resume, retryCaps };
      if (directS3 && !initialPartyRef.current) {
        setWorkerRetry(retry);
        setStatusMsg("Unsupported format");
      } else {
        setSession(null);
        setSelection(retry);
        setStatusMsg("Converting for this browser…");
      }
      return true;
    };
    const unsupportedStreams = () => element?.error?.code === MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED &&
      element.error.message.includes("NO_SUPPORTED_STREAMS");
    const onRenewableError = () => {
      if (!unsupportedStreams()) return;
      playback.abort();
      onMediaError();
    };
    const onMediaError = () => {
      if (!element?.error || element.error.code === MediaError.MEDIA_ERR_ABORTED) return;
      if (unsupportedStreams() && retryFormat()) return;
      fail(element.error.code === MediaError.MEDIA_ERR_NETWORK
        ? "The connection to the stream was lost."
        : "The player couldn't decode this video.");
    };
    const onSeeking = () => {
      if (!element || cancelled || failed || !element.readyState) return;
      const positionMs = Math.round(element.currentTime * 1000);
      if (positionMs >= streamStartMs - 1 && positionMs < generatedEndMs) return;
      setSelection({
        ...resume,
        positionMs,
        paused: element.paused,
        rate: element.playbackRate,
      });
    };

    async function boot() {
      try {
        const source = await openMediaPlayback({
          item_id: itemId,
          media_file_id: selection.fileId,
          start_position_ms: effectiveStartMs > 0 ? effectiveStartMs : null,
          audio_stream_index: selection.audioIndex,
          subtitle_stream_index: null,
          capabilities: useMpv ? MPV_CAPABILITIES : selection.retryCaps ?? HTML5_CAPABILITIES,
        }, {
          signal: playback.signal,
          owner,
          player: useMpv ? "mpv" : "video",
          onFileSelected: (fileId) => { resume = { ...selection, fileId }; },
        });
        if (cancelled) return;
        const res = source.session;
        const { media_file_id, delivery, decision_reason, markers, subtitles } = res;
        directS3 = delivery === "s3_direct";
        setSession({ media_file_id, delivery, decision_reason, markers, subtitles, encrypted: Boolean(res.decryption) });

        if (useMpv) {
          let url: string;
          if (res.delivery === "s3_direct" && res.decryption) {
            const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
            if (!resolve) {
              setMpvError("This build has no local decryptor for mpv to read encrypted S3 through.");
              return;
            }
            // The desktop loopback decryptor: mpv reads plain bytes from 127.0.0.1.
            url = await resolve(res.stream_url, res.decryption, "video/mp4");
          } else if (res.delivery === "s3_direct") {
            url = res.stream_url;
          } else {
            url = `${prismClient.absoluteUrl(res.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          }
          if (cancelled) return;
          setStatusMsg("Starting mpv...");
          const started = await startMpvEngine(mpvBridge, {
            url,
            startPositionMs: effectiveStartMs,
            decryption: res.decryption,
            // Sidecar .srt / .vtt files, through the same token URLs the <track> elements use.
            subtitles: res.subtitles.map((sub) => ({
              url: `${prismClient.absoluteUrl(sub.url)}${sub.url.includes("?") ? "&" : "?"}token=${encodeURIComponent(accessToken ?? "")}`,
              title: sub.label,
              lang: sub.language,
            })),
          });
          if (cancelled) {
            if (started.ok) void started.engine.destroy();
            return;
          }
          if (!started.ok) {
            setMpvError(started.error);
            return;
          }
          mpv = started.engine;
          const engine = started.engine;
          if (selection.paused) void engine.pause();
          mpvClockRef.current = { positionMs: effectiveStartMs, durationMs: 0 };
          if (res.delivery === "s3_direct") {
            let paused = selection.paused;
            engine.subscribe((evt) => {
              if (evt.kind === "paused") paused = evt.paused;
            });
            keepLinkFresh({
              session: res,
              signal: playback.signal,
              onFailed: (message) => {
                resume = { ...resume, positionMs: mpvClockRef.current.positionMs, paused };
                renewalFailed(message);
              },
              apply: async (renewed) => {
                const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
                const next = renewed.decryption && resolve
                  ? await resolve(renewed.stream_url, renewed.decryption, "video/mp4")
                  : renewed.stream_url;
                playback.signal.throwIfAborted();
                const wasPaused = paused;
                await engine.load({
                  url: next,
                  startPositionMs: mpvClockRef.current.positionMs,
                  decryption: renewed.decryption,
                });
                if (wasPaused && !playback.signal.aborted) await engine.pause();
              },
            });
          }
          mpv.subscribe((evt) => {
            if (evt.kind === "position") mpvClockRef.current.positionMs = evt.positionMs;
            if (evt.kind === "duration") mpvClockRef.current.durationMs = evt.durationMs;
          });
          setMpvEngine(mpv);
          setStatusMsg("Playing with mpv");
          return;
        }

        const video = videoRef.current;
        if (!video) return;
        element = video;
        for (const event of frameEvents) video.addEventListener(event, rememberFrame);
        video.defaultPlaybackRate = selection.rate;

        if (source.kind !== "session") {
          if (source.kind === "direct") {
            video.addEventListener("error", onRenewableError);
            keepLinkFresh({
              session: res,
              signal: playback.signal,
              media: video,
              onFailed: renewalFailed,
              apply: async (renewed) => swapMediaSource(video, await source.renew(renewed), playback.signal),
            });
          } else {
            video.addEventListener("error", onMediaError);
          }
          video.src = source.url;
          video.currentTime = effectiveStartMs / 1000;
          setStatusMsg("Playing");
        } else if (res.delivery === "worker_stream") {
          const url = `${prismClient.absoluteUrl(res.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          video.addEventListener("error", onMediaError);
          video.src = url;
          video.currentTime = effectiveStartMs / 1000;
          setStatusMsg("Playing");
        } else if (res.delivery === "worker_hls") {
          const hlsUrl = `${prismClient.absoluteUrl(res.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          // hls.js loads only for a transcode; direct play never needs it.
          const { default: HlsPlayer } = await import("hls.js");
          if (cancelled) return;
          if (HlsPlayer.isSupported()) {
            streamStartMs = res.stream_start_ms ?? effectiveStartMs;
            knownDurationMs = res.duration_ms ?? null;
            const targetMs = knownDurationMs && knownDurationMs > 0
              ? Math.min(effectiveStartMs, knownDurationMs)
              : effectiveStartMs;
            hls = new HlsPlayer({
              startPosition: (targetMs - streamStartMs) / 1000,
              timelineOffset: streamStartMs / 1000,
              xhrSetup: (xhr) => {
                if (accessToken) {
                  xhr.setRequestHeader("Authorization", `Bearer ${accessToken}`);
                }
              },
            });
            hls.on(HlsPlayer.Events.LEVEL_UPDATED, (_, { details }) => {
              generatedEndMs = details.live ? Math.round(details.edge * 1000) : Infinity;
            });
            hls.on(HlsPlayer.Events.ERROR, (_, data) => {
              const message = streamFailure(data.response?.code);
              if (message) return fail(message);
              if (!data.fatal) return;
              if (data.details === HlsPlayer.ErrorDetails.BUFFER_ADD_CODEC_ERROR ||
                  data.details === HlsPlayer.ErrorDetails.BUFFER_INCOMPATIBLE_CODECS_ERROR ||
                  data.details === HlsPlayer.ErrorDetails.MANIFEST_INCOMPATIBLE_CODECS_ERROR) {
                if (retryFormat()) return;
                return fail("This browser can't play the stream's format. Try another version or browser.");
              }
              fail(`Couldn't play the stream (${data.details}).`);
            });
            hls.loadSource(hlsUrl);
            video.addEventListener("seeking", onSeeking);
            hls.attachMedia(knownDurationMs && knownDurationMs > 0
              ? { media: video, overrides: { duration: knownDurationMs / 1000 } }
              : video);
            video.currentTime = targetMs / 1000;
          } else {
            video.addEventListener("error", onMediaError);
            video.src = hlsUrl;
            video.currentTime = (effectiveStartMs - (res.stream_start_ms ?? effectiveStartMs)) / 1000;
          }
          setStatusMsg("Playing (Worker HLS)");
        }
      } catch (err) {
        fail(err instanceof Error ? err.message : "Playback failed");
      }
    }

    boot();

    const saveSpot = () => {
      if (castingActiveRef.current || owner !== progressOwner()) return;
      let posMs: number;
      let pct: number;
      let rate = 1;
      if (mpv) {
        const { positionMs, durationMs } = mpvClockRef.current;
        if (!durationMs) return;
        posMs = positionMs;
        pct = Math.min(1, positionMs / durationMs);
      } else {
        const video = element;
        if (!video || video.error || video.readyState < 1 || video.seeking || !Number.isFinite(video.duration) || video.duration <= 0) return;
        posMs = Math.round(video.currentTime * 1000);
        pct = Math.min(1, posMs / (knownDurationMs || video.duration * 1000));
        rate = video.playbackRate;
      }
      saveProgress(itemId, {
        position_ms: posMs,
        percent_complete: pct,
        playback_rate: rate,
        completed: pct >= 0.92,
        selected_audio_stream: selection.audioIndex,
        selected_subtitle_stream: null,
      });
    };
    const syncInterval = window.setInterval(saveSpot, 5000);
    // A reload or a closed tab keeps the exact spot, not the last 5 s tick's.
    window.addEventListener("pagehide", saveSpot);

    return () => {
      cancelled = true;
      releaseAirPlaySource();
      window.clearInterval(syncInterval);
      window.removeEventListener("pagehide", saveSpot);
      saveSpot();
      for (const event of frameEvents) element?.removeEventListener(event, rememberFrame);
      element?.removeEventListener("error", onMediaError);
      element?.removeEventListener("error", onRenewableError);
      element?.removeEventListener("seeking", onSeeking);
      hls?.destroy();
      if (element) {
        element.pause();
        element.removeAttribute("src");
        element.load();
      }
      if (mpv) {
        void mpv.destroy();
        setMpvEngine(null);
      }
      playback.abort();
    };
    // mpvBridge is fixed for the life of the page, so wantMpv covers it.
  }, [itemId, accessToken, workerId, selection, wantMpv, error, releaseAirPlaySource, openMediaPlayback]);

  // mpv draws under the webview: clear the page behind the player while it plays.
  useEffect(() => {
    if (!mpvEngine) return;
    document.documentElement.classList.add("prism-native-video");
    return () => document.documentElement.classList.remove("prism-native-video");
  }, [mpvEngine]);

  // Markers detected or edited while this plays (skip buttons, Up Next) take effect at once.
  useServerEvent((evt) => {
    if (evt.type !== "markers_updated" || evt.item_id !== itemId) return;
    void prismClient
      .listItemMarkers(itemId)
      .then((markers) => setSession((s) => (s ? { ...s, markers } : s)))
      .catch(() => {});
  });

  // Show the Up Next countdown when an episode ends or reaches its credits marker.
  const creditsStartMs = session?.markers?.find((m) => m.marker_type === "credits")?.start_ms ?? null;
  // Intro, recap, credits and preview starts, ticked on the scrub bar.
  const scrubMarks = useMemo<ScrubMark[]>(
    () =>
      (session?.markers ?? []).map((m) => ({
        atMs: m.start_ms,
        label: m.marker_type.charAt(0).toUpperCase() + m.marker_type.slice(1),
      })),
    [session?.markers],
  );
  useEffect(() => {
    if (!nextEpisode || !onPlayNext || partyRoom || casting.castState.active) return;
    if (mpvEngine) {
      return mpvEngine.subscribe((evt) => {
        if (evt.kind === "eof") setUpNextActive(true);
        if (evt.kind === "position" && creditsStartMs !== null && evt.positionMs >= creditsStartMs) {
          setUpNextActive(true);
        }
      });
    }
    if (!videoEl) return;
    const onEnded = () => setUpNextActive(true);
    const onTime = () => {
      if (creditsStartMs !== null && videoEl.currentTime * 1000 >= creditsStartMs) {
        setUpNextActive(true);
      }
    };
    videoEl.addEventListener("ended", onEnded);
    videoEl.addEventListener("timeupdate", onTime);
    return () => {
      videoEl.removeEventListener("ended", onEnded);
      videoEl.removeEventListener("timeupdate", onTime);
    };
  }, [nextEpisode, onPlayNext, partyRoom, casting.castState.active, mpvEngine, videoEl, creditsStartMs]);

  const showUpNext = Boolean(
    nextEpisode && onPlayNext && upNextActive && !upNextDismissed && !partyRoom && !casting.castState.active,
  );
  const handlePlayNext = useCallback(() => {
    if (!nextEpisode || !onPlayNext) return;
    onPlayNext({ id: nextEpisode.id, title: nextEpisode.title, startPositionMs: 0 });
  }, [nextEpisode, onPlayNext]);

  return (
    <Sheet
      tone={mpvEngine ? "clear" : "black"}
      onClose={onClose}
      data-testid="video-player-modal"
      data-engine={mpvEngine ? "mpv" : "html5"}
    >
      <div className="flex flex-wrap items-center justify-between gap-2 px-3 sm:px-5 py-3 border-b border-zinc-800 bg-zinc-950/90 text-white">
        <div className="flex flex-1 basis-56 items-center gap-3 min-w-0">
          <h2 className="font-semibold text-sm truncate">{title}</h2>
          {session && (
            <Badge
              variant={!error && !workerRetry && session.delivery === "s3_direct" ? "success" : "secondary"}
              data-testid="playback-delivery-badge"
              data-reason={session.decision_reason}
              data-file-id={session.media_file_id}
              title={session.decision_reason}
            >
              {session.delivery === "s3_direct" ? (
                <span className="inline-flex items-center gap-1">
                  <ShieldCheck className="h-3 w-3" />
                  {session.encrypted ? "Direct Encrypted S3" : "Direct S3"}
                </span>
              ) : session.delivery === "worker_hls" ? (
                "Worker HLS"
              ) : (
                "Worker Direct Play"
              )}
            </Badge>
          )}
          <span className="text-xs text-zinc-400 hidden sm:inline">
            {paused && !mpvEngine && statusMsg.startsWith("Playing") ? "Paused" : statusMsg}
          </span>
        </div>
        <div className="flex min-w-0 w-full items-center justify-end gap-1.5 ml-auto sm:w-auto sm:max-w-full sm:flex-wrap">
          {!workerRetry && (
            <div className="hidden md:flex mr-2">
              <AutoSkipToggles prefs={prefs} onChange={updatePrefs} />
            </div>
          )}
          {!partyRoom && !casting.castState.active && !casting.airplayActive && (
            <VideoTrackControls versions={versions} fileId={selection.fileId ?? session?.media_file_id ?? null}
              audioIndex={selection.audioIndex} native={wantMpv} disabled={casting.castState.busy || partyBusy}
              onSelect={selectTrack} />
          )}
          {!error && !workerRetry && !partyRoom && session && !mpvEngine && (
            <Button
              variant="outline"
              size="sm"
              disabled={partyBusy}
              onClick={async () => {
                setPartyBusy(true);
                try {
                  const room = await prismClient.createWatchParty({
                    item_id: itemId,
                    media_file_id: session.media_file_id,
                    name: null,
                    control_mode: "host_only",
                    start_position_ms: currentMs(),
                  });
                  setPartyRoom(room);
                } catch (err) {
                  toast(err instanceof Error ? err.message : "Could not start a watch party", "error");
                } finally {
                  setPartyBusy(false);
                }
              }}
              data-testid="watch-party-btn"
              aria-label="Watch together"
            >
              <Users className="h-4 w-4" />
              <span className="hidden lg:inline">Watch together</span>
            </Button>
          )}
          {!error && !partyRoom && session && !mpvEngine && <CastButtons casting={casting} />}
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              const posMs = currentMs();
              useAudioStore.getState().playFromVideoHandoff(itemId, title, posMs);
              onClose();
            }}
            data-testid="minimize-to-audio-btn"
            aria-label="Audio only"
          >
            <Headphones className="h-4 w-4" />
            <span className="hidden lg:inline">Audio only</span>
          </Button>
          <Button variant="ghost" size="icon" aria-label="Close player" onClick={onClose} data-testid="close-player-btn">
            <X className="h-5 w-5" />
          </Button>
        </div>
      </div>

      <div className="flex-1 min-h-0 flex flex-col md:flex-row">
      <div className="flex-1 min-h-0 flex items-center justify-center p-4 relative">
        {error ? (
          <div className="rounded-lg border border-red-900 bg-red-950/60 p-4 text-sm text-red-200 max-w-lg">
            <p role="alert">{error}</p>
            <Button className="mt-3" variant="outline" size="sm"
              onClick={() => selectTrack(selection.fileId, selection.audioIndex)}>
              Retry playback
            </Button>
          </div>
        ) : mpvEngine ? (
          <MpvStage engine={mpvEngine} trickplayCues={trickplayCues} marks={scrubMarks} />
        ) : (
          <video
            ref={setVideoNode}
            controls={!partyRoom && !casting.castState.active}
            autoPlay={!selection.paused}
            onPlay={() => setPaused(false)}
            onPause={() => setPaused(true)}
            playsInline
            className={casting.castState.active || (workerRetry && !casting.airplayActive) ? "hidden" : "max-h-full max-w-full rounded-lg bg-black shadow-2xl"}
            data-testid="prism-video-element"
          >
            {/* Browsers read WebVTT (SRT is converted by the worker); ASS stays with mpv. */}
            {session?.subtitles.filter((sub) => sub.format === "srt" || sub.format === "vtt").map((sub) => (
              <track
                key={sub.id}
                kind="subtitles"
                label={sub.label}
                srcLang={sub.language ?? "en"}
                src={`${prismClient.absoluteUrl(sub.url)}${sub.url.includes("?") ? "&" : "?"}token=${encodeURIComponent(accessToken ?? "")}`}
                default={sub.is_default}
              />
            ))}
          </video>
        )}
        {workerRetry && !casting.castState.active && !casting.airplayActive && (
          <div className="max-w-sm text-center text-sm text-zinc-200">
            <p role="status">This browser can't play the original file. Your worker can convert it while you watch.</p>
            <Button className="mt-3" disabled={casting.castState.busy} autoFocus
              onClick={() => {
                setSession(null);
                setSelection(workerRetry);
                setWorkerRetry(null);
                setStatusMsg("Converting for this browser…");
              }}>
              Play through worker
            </Button>
          </div>
        )}
        {!error && mpvError && mpvNoticeOpen && (
          <MpvFallbackNotice error={mpvError} onDismiss={() => setMpvNoticeOpen(false)} />
        )}
        {!error && casting.castState.active && <CastActiveBar casting={casting} title={title} />}
        {!error && !workerRetry && !casting.castState.active && !mpvEngine && !partyRoom && (
          <TrickplayScrubBar video={videoEl} cues={trickplayCues} marks={scrubMarks}
            startPositionMs={selection.positionMs}
            onSeekWhileLoading={(positionMs) => setSelection((current) => ({ ...current, positionMs }))} />
        )}
        {!error && !workerRetry && !casting.castState.active && !mpvEngine && (
          <SkipMarkerOverlay
            video={videoEl}
            markers={session?.markers ?? []}
            disabled={Boolean(partyRoom)}
            autoSkipIntro={prefs?.auto_skip_intro ?? false}
            autoSkipCredits={prefs?.auto_skip_credits ?? false}
          />
        )}
        {!error && showUpNext && nextEpisode && (
          <UpNextOverlay
            nextEpisode={nextEpisode}
            onPlayNow={handlePlayNext}
            onCancel={() => setUpNextDismissed(true)}
          />
        )}
      </div>
      {partyRoom && (
        <WatchPartyPanel
          room={partyRoom}
          snapshot={watchParty.snapshot}
          controller={watchParty.controller}
          connected={watchParty.connected}
          video={videoEl}
          onLeave={() => {
            void prismClient.leaveWatchParty(partyRoom.id).catch(() => undefined);
            videoRef.current?.pause();
            setPartyRoom(null);
          }}
          onEnd={() => {
            void prismClient.closeWatchParty(partyRoom.id).catch(() => undefined);
            videoRef.current?.pause();
            setPartyRoom(null);
          }}
        />
      )}
      </div>
    </Sheet>
  );
}
