import "./VideoPlayer.css";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Headphones, Info, Users, X } from "lucide-react";
import type { ClientCapabilitiesDto, PlaybackSessionResponse, WatchPartyRoomDto } from "@prism/api-client";
import {
  HTML5_CAPABILITIES,
  MPV_CAPABILITIES,
  compatibleHlsRetry,
  findNextEpisode,
  mediaDurationMs,
  mediaPositionMs,
  missingDirectCodec,
  seekMediaMs,
  startMpvEngine,
  type MissingDirectCodec,
  type PlayerEngine,
} from "@prism/player";
import { Button, Sheet, cn, toast, type ScrubMark } from "@prism/ui";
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
import { useTrickplayCues } from "./TrickplayPreview";
import { VideoControls } from "./VideoControls";
import { UpNextOverlay } from "./UpNextOverlay";
import { VideoTrackControls } from "./VideoTrackControls";
import { useServerEvent } from "../lib/serverEvents";
import { progressOwner, saveProgress } from "../lib/progressSync";
import { createMediaPlayback } from "../lib/mediaPlayback";
import { usePlayerPresence } from "../lib/playerPresence";
import { attachWorkerHls, nativeHlsUrl, streamFailure } from "../lib/workerHls";
import {
  CONNECTION_LOST, askWorker, awaitWorker, cleared, resumedInVain, unreachable, watchWorkerFile, type Resumed,
} from "../lib/workerStream";
import { attachVideoSubtitles, embeddedSubtitle, preferredSidecar, selectedSidecar } from "../lib/videoSubtitles";
import { keepLinkFresh, swapMediaSource } from "../lib/linkRenewal";

interface PlaybackSelection {
  fileId: string | null;
  audioIndex: number | null;
  sidecarId?: string | null;
  positionMs: number;
  paused: boolean;
  rate: number;
  retryCaps?: ClientCapabilitiesDto;
  videoRetry?: "capped" | "decode";
  resumed?: Resumed;
}

type PlaybackDetails = Pick<PlaybackSessionResponse,
  "media_file_id" | "delivery" | "decision_reason" | "markers" | "series_tracks"
> & { encrypted: boolean };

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
  const workerId = useAuthStore((s) => s.workerId);
  const [session, setSession] = useState<PlaybackDetails | null>(null);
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
  const filesRef = useRef(detailQuery.data?.files);
  filesRef.current = detailQuery.data?.files;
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
  const mpvPointRef = useRef(selection);
  const currentMs = () => {
    if (mpvEngineRef.current) return mpvPointRef.current.positionMs;
    const video = videoRef.current;
    if (video && video.readyState >= 1) return Math.floor(mediaPositionMs(video));
    return workerRetry?.positionMs ?? selection.positionMs;
  };
  const audioIndex = selection.audioIndex ?? session?.series_tracks?.audio_stream_index ?? null;
  const castSource = {
    itemId,
    mediaFileId: selection.fileId ?? session?.media_file_id ?? null,
    audioStreamIndex: audioIndex,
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
      setUpNextActive(false);
      setWorkerRetry((retry) => retry && { ...retry, positionMs: posMs });
      const video = videoRef.current;
      if (video) {
        // Cancel pending autoplay before the seek makes the local player ready.
        video.pause();
        seekMediaMs(video, posMs);
      }
    },
    onEnded: () => {
      if (nextEpisode && onPlayNext) {
        onPlayNext({ id: nextEpisode.id, title: nextEpisode.title, startPositionMs: 0 });
        return "next";
      }
      // Leave the picture here at the end too, or closing it would save where casting began.
      const video = videoRef.current;
      if (video?.duration) seekMediaMs(video, video.duration * 1000);
      return "stop";
    },
    failed: error !== null,
  });
  const { releaseAirPlaySource } = casting;
  const castingVideo = casting.castState.busy || casting.castState.active;
  const posterId = detailQuery.data?.summary.poster_artifact_id ?? null;
  const transport = !partyRoom ? "solo" : watchParty.kind === "live" ? watchParty.controller : "blocked";
  const sessionPlayer = wantMpv ? mpvEngine : videoEl;
  useVideoMediaSession(castingVideo || (workerRetry && !casting.airplayActive) ? null : sessionPlayer, {
    title,
    subtitle: detailQuery.data?.summary.subtitle ?? null,
    artworkUrl: posterId ? prismClient.absoluteUrl(`/api/v1/artifacts/${posterId}`) : null,
  }, transport);
  const castingActiveRef = useRef(false);
  castingActiveRef.current = casting.castState.active;
  const reportPlayer = usePlayerPresence(!partyRoom && !workerRetry && !castingVideo && !casting.airplayActive);
  const versions = (detailQuery.data?.files ?? []).filter((f) => f.role === "primary" || f.role === "version");
  const trackProfile = prismClient.profileSignal;
  const trackWrites = useRef(Promise.resolve());
  const rememberLanguage = (
    series: PlaybackDetails["series_tracks"],
    kind: "audio_language" | "subtitle_language",
    language: string | null | undefined,
  ) => {
    if (trackProfile.aborted || !series || !language || /^(und|mul|mis|zxx)$/i.test(language)) return;
    trackWrites.current = trackWrites.current.then(async () => {
      if (trackProfile.aborted) return;
      await prismClient.setItemPrefs(series.series_id, {
        expected_profile_key: series.profile_key, [kind]: language,
      });
    }).catch(() => {
      if (!trackProfile.aborted) toast("Could not save the language choice for this series.", "error");
    });
  };
  const rememberAudio = (language: string | null | undefined) =>
    rememberLanguage(session?.series_tracks, "audio_language", language);
  const selectTrack = (fileId: string | null, audioIndex: number | null) => {
    const video = videoRef.current;
    const point = mpvEngine ? mpvPointRef.current : selection;
    const loaded = video && video.readyState >= 1;
    setSelection({
      fileId,
      audioIndex,
      sidecarId: fileId === (session?.media_file_id ?? point.fileId) ? selectedSidecar(video, point.sidecarId) : undefined,
      positionMs: currentMs(),
      paused: loaded ? video.paused : point.paused,
      rate: loaded ? video.playbackRate : point.rate,
      retryCaps: fileId === selection.fileId ? selection.retryCaps : undefined,
      videoRetry: fileId === selection.fileId && (selection.videoRetry === "decode" || audioIndex === selection.audioIndex)
        ? selection.videoRetry : undefined,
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
    const playback = new AbortController();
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
        positionMs: Math.round(mediaPositionMs(element)),
        paused: element.paused,
        rate: element.playbackRate,
      };
    };
    const frameEvents = ["timeupdate", "seeked", "playing", "pause", "ratechange"];
    // What the viewer last asked for, even if the stream broke before it showed.
    let seekingToMs: number | null = null;
    let pressedPause = selection.paused;
    const fail = (message: string) => {
      if (failed || cancelled) return;
      rememberFrame();
      failed = true;
      setWorkerRetry(null);
      setSelection({ ...resume, sidecarId: selectedSidecar(element, resume.sidecarId) });
      setError(message || "Playback failed.");
      setStatusMsg("Playback stopped");
    };
    const useBrowser = (message: string) => {
      if (cancelled || failed || owner !== progressOwner()) return;
      failed = true;
      setMpvError(message);
      setMpvEngine(null);
      setSelection(resume);
      setSession(null);
      setStatusMsg("Switching to HTML5…");
    };
    const browserCaps = (missing?: MissingDirectCodec) => {
      if (typeof window.MediaSource?.isTypeSupported !== "function") return undefined;
      return compatibleHlsRetry((type) => MediaSource.isTypeSupported(type), HTML5_CAPABILITIES, missing) ?? undefined;
    };
    const hlsCaps = selection.retryCaps ?? (selection.videoRetry ? browserCaps() : undefined);
    const retryCappedVideo = () => {
      if (cancelled || failed || selection.videoRetry || owner !== progressOwner()) return false;
      rememberFrame();
      failed = true;
      setSession(null);
      setSelection({
        ...resume,
        sidecarId: selectedSidecar(element, resume.sidecarId),
        videoRetry: "capped",
      });
      setStatusMsg("Converting to fit the bitrate limit…");
      return true;
    };
    const resumeStream = () => {
      if (!element || cancelled || failed || owner !== progressOwner()) return false;
      rememberFrame();
      // A seek may be what found the stream gone.
      const positionMs = seekingToMs ?? resume.positionMs;
      if (resumedInVain(selection.resumed, positionMs)) return false;
      failed = true;
      setSession(null);
      // A player that ran out of stream or failed reports itself as paused.
      const paused = element.error ? pressedPause : element.paused && !element.ended;
      setSelection({
        ...resume, sidecarId: selectedSidecar(element, resume.sidecarId), paused, positionMs,
        resumed: { positionMs, at: Date.now() },
      });
      setStatusMsg("Resuming…");
      return true;
    };
    const resumeMpv = (positionMs = resume.positionMs) => {
      if (cancelled || failed || owner !== progressOwner() || resumedInVain(selection.resumed, positionMs)) return false;
      failed = true;
      setSelection({ ...resume, positionMs, resumed: { positionMs, at: Date.now() } });
      return true;
    };
    const retryFormat = (problem?: MissingDirectCodec | "decode") => {
      if (cancelled || failed || hlsCaps || owner !== progressOwner()) return false;
      const retryCaps = problem === "decode" ? browserCaps() ?? HTML5_CAPABILITIES : browserCaps(problem);
      if (!retryCaps) return false;
      failed = true;
      const retry: PlaybackSelection = {
        ...resume,
        sidecarId: selectedSidecar(element, resume.sidecarId),
        retryCaps,
        videoRetry: problem === "decode" ? "decode" : resume.videoRetry,
      };
      if (directS3 && !initialPartyRef.current) {
        element?.pause();
        playback.abort();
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
    const onMediaError = () => {
      if (!element?.error || element.error.code === MediaError.MEDIA_ERR_ABORTED) return;
      if (unsupportedStreams() && retryFormat()) return;
      fail(element.error.code === MediaError.MEDIA_ERR_NETWORK
        ? "The connection to the stream was lost."
        : "The player couldn't decode this video.");
    };
    const reopen = (positionMs: number) => {
      if (!element || cancelled || failed) return;
      setSelection({
        ...resume,
        sidecarId: selectedSidecar(element, resume.sidecarId),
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
          retry_capped_video: selection.videoRetry === "capped" || undefined,
          retry_video_decode: selection.videoRetry === "decode" || undefined,
          subtitle_stream_index: null,
          // mpv selects saved soundtracks in the original file. An explicit
          // request from the conversion controls keeps selection on the worker.
          capabilities: useMpv ? {
            ...MPV_CAPABILITIES, supports_audio_track_selection: selection.audioIndex === null,
          } : hlsCaps ?? HTML5_CAPABILITIES,
        }, {
          signal: playback.signal,
          owner,
          player: useMpv ? "mpv" : "video",
          onRenewalDenied: fail,
          onFileSelected: (fileId) => { resume = { ...selection, fileId }; },
        });
        if (cancelled) return;
        const res = source.session;
        const { media_file_id, delivery, decision_reason, markers, series_tracks } = res;
        // mpv lists the tracks inside the file itself.
        const subtitles = useMpv ? res.subtitles.filter((track) => track.stream_index == null) : res.subtitles;
        if (resume.audioIndex === null && series_tracks?.audio_stream_index != null) {
          resume = { ...resume, audioIndex: series_tracks.audio_stream_index };
        }
        if (resume.sidecarId === undefined && series_tracks?.subtitle_language) {
          resume = { ...resume, sidecarId: preferredSidecar(subtitles, series_tracks.subtitle_language, useMpv) };
        }
        directS3 = delivery === "s3_direct";
        setSession({ media_file_id, delivery, decision_reason, markers, series_tracks, encrypted: Boolean(res.decryption) });

        if (useMpv) {
          let url: string;
          if (res.delivery === "s3_direct" && res.decryption) {
            const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
            if (!resolve) {
              useBrowser("This build has no local decryptor for mpv to read encrypted S3 through.");
              return;
            }
            // The desktop loopback decryptor: mpv reads plain bytes from 127.0.0.1.
            url = await resolve(res.stream_url, res.decryption, "video/mp4", playback.signal);
          } else if (res.delivery === "s3_direct") {
            url = res.stream_url;
          } else if (res.delivery === "worker_hls") {
            url = nativeHlsUrl(res);
          } else {
            url = prismClient.playerStreamUrl(res);
          }
          if (cancelled) return;
          setStatusMsg("Starting mpv...");
          const sidecars = () => subtitles.flatMap((sub) => {
            const source = prismClient.workerSubtitleUrl(res.session_id, sub, useAuthStore.getState().accessToken);
            if (!source) {
              toast(`Could not open ${sub.label} subtitles. Reopen the video to try again.`, "error");
              return [];
            }
            return [{ id: sub.id, selected: sub.id === resume.sidecarId, url: source, title: sub.label, lang: sub.language }];
          });
          const initialAudio = delivery === "worker_hls" ? null : resume.audioIndex;
          /** Opens the film again if mpv lost its stream. False if the film itself ended or failed there. */
          const recoverMpv = async (positionMs?: number, broken = false) => {
            if (delivery === "s3_direct") return !broken && resumeMpv(positionMs);
            const first = await askWorker(url, playback.signal);
            // The worker still sends this film, so mpv can't play it.
            if (broken && first.status >= 200 && first.status < 300) return false;
            if (!cancelled) setStatusMsg("Reconnecting…");
            const request = unreachable(first.status) ? await awaitWorker(url, playback.signal).catch(() => undefined) : first;
            // Nothing is listening any more, so there is no end to report either.
            if (request === undefined || cancelled || failed || owner !== progressOwner()) return true;
            const message = request ? cleared(request.status) ? null : streamFailure(request.status) : CONNECTION_LOST;
            if (message) fail(message);
            const lost = message !== null || resumeMpv(positionMs);
            if (!lost) setStatusMsg("Playing with mpv");
            return lost;
          };
          const started = await startMpvEngine(mpvBridge, {
            url,
            mode: initialAudio != null
              ? { select_audio: { index: initialAudio, paused: selection.paused } }
              : selection.paused ? "paused" : "play",
            startPositionMs: effectiveStartMs,
            decryption: res.decryption,
            subtitles: sidecars(),
          }, {
            hls: delivery !== "worker_hls" ? undefined : {
              startMs: res.stream_start_ms ?? effectiveStartMs,
              durationMs: res.duration_ms ?? null,
              reopen: (positionMs, state) => {
                if (cancelled || failed || owner !== progressOwner()) return;
                setUpNextActive(false);
                setSelection({ ...resume, positionMs, ...state });
              },
            },
            endedEarly: recoverMpv,
          });
          if (cancelled) {
            if (started.ok) void started.engine.destroy();
            return;
          }
          if (!started.ok) {
            useBrowser(started.error);
            return;
          }
          mpv = started.engine;
          const engine = started.engine;
          mpvPointRef.current = resume;
          let ended = false;
          // mpv temporarily pauses to select the stream. Until that succeeds,
          // fallback must keep the requested play state and soundtrack.
          let selectingAudio = initialAudio != null;
          let restoreSubtitle = resume.sidecarId === null ? "off"
            : resume.sidecarId === undefined ? series_tracks?.subtitle_language : undefined;
          const changed = reportPlayer({
            sessionId: res.session_id, signal: playback.signal, owner,
            controls: engine,
            snapshot: () => ended || failed ? null : {
              state: resume.paused ? "paused" : "playing", position_ms: Math.max(0, Math.round(resume.positionMs)),
            },
          });
          engine.subscribe((event) => {
            if (cancelled || failed) return;
            if (event.kind === "playbackError") {
              void recoverMpv(undefined, true).then((recovered) => {
                if (recovered || cancelled || failed) return;
                if (delivery !== "worker_hls") return useBrowser(event.message);
                setMpvError(event.message);
                fail(event.message);
              });
              return;
            }
            if (event.kind === "position") {
              if (ended || resume.paused && resume.positionMs !== event.positionMs) changed?.();
              ended = false;
              resume = { ...resume, positionMs: event.positionMs };
            }
            if (event.kind === "duration") knownDurationMs = event.durationMs;
            if (event.kind === "paused" && !selectingAudio) {
              resume = { ...resume, paused: event.paused };
              changed?.();
            }
            if (event.kind === "rate") resume = { ...resume, rate: event.rate };
            if (event.kind === "tracks") {
              const audio = event.tracks.find((track) => track.trackType === "audio" && track.selected);
              if (selectingAudio && audio?.sourceIndex !== initialAudio) return;
              selectingAudio = false;
              if (delivery !== "worker_hls" && audio?.sourceIndex != null) resume = { ...resume, audioIndex: audio.sourceIndex };
              if (restoreSubtitle && event.tracks.some(track => track.trackType === "sub")) {
                const target = restoreSubtitle === "off" ? null : embeddedSubtitle(event.tracks, restoreSubtitle)?.id;
                restoreSubtitle = undefined;
                if (target !== undefined) {
                  void engine.setSubtitleTrack(target).catch(() => {
                    if (!cancelled) toast("Could not restore subtitles.", "error");
                  });
                }
              }
              if (event.tracks.some((track) => track.sidecarId != null)) {
                const subtitle = event.tracks.find((track) => track.trackType === "sub" && track.selected);
                resume = { ...resume, sidecarId: subtitle ? subtitle.sidecarId : null };
              }
            }
            mpvPointRef.current = resume;
            if (event.kind === "eof") {
              ended = true;
              changed?.();
              saveSpot();
            }
          });
          if (cancelled || failed) return;
          await engine.setRate(selection.rate);
          if (cancelled || failed) return;
          if (res.delivery === "s3_direct") {
            keepLinkFresh({
              session: res,
              signal: playback.signal,
              onFailed: fail,
              reopen: resumeMpv,
              apply: async (renewed) => {
                const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
                const next = renewed.decryption && resolve
                  ? await resolve(renewed.stream_url, renewed.decryption, "video/mp4", playback.signal)
                  : renewed.stream_url;
                playback.signal.throwIfAborted();
                await engine.load({
                  url: next,
                  mode: "renew",
                  startPositionMs: resume.positionMs,
                  decryption: renewed.decryption,
                  subtitles: sidecars(),
                });
              },
            });
          }
          setMpvEngine(mpv);
          setStatusMsg("Playing with mpv");
          return;
        }

        const video = videoRef.current;
        if (!video) return;
        element = video;
        for (const event of frameEvents) video.addEventListener(event, rememberFrame);
        video.addEventListener("seeking", () => { seekingToMs = Math.round(mediaPositionMs(video)); }, { signal: playback.signal });
        video.addEventListener("seeked", () => { seekingToMs = null; }, { signal: playback.signal });
        video.addEventListener("play", () => { pressedPause = false; }, { signal: playback.signal });
        video.addEventListener("pause", () => { pressedPause ||= !video.error; }, { signal: playback.signal });
        video.defaultPlaybackRate = selection.rate;

        if (delivery !== "worker_hls") {
          video.addEventListener("error", () => {
            const decodeFailed = video.error?.code === MediaError.MEDIA_ERR_DECODE && video.videoWidth > 0;
            if ((source.kind === "direct" || delivery === "worker_stream") && !decodeFailed && !unsupportedStreams()) return;
            if (!decodeFailed || !retryFormat("decode")) onMediaError();
            if (source.kind === "direct") playback.abort();
          }, { signal: playback.signal });
        }
        if (delivery !== "worker_hls" && !hlsCaps) {
          let playingAt: number | undefined;
          const startEvents = ["playing", "seeked"];
          const markStart = () => { playingAt = video.currentTime; };
          const checkTracks = () => {
            if (playingAt === undefined || video.currentTime - playingAt < 0.25) return;
            if (video.paused || video.seeking || video.ended || video.error || video.readyState < video.HAVE_CURRENT_DATA) return;
            if (castingActiveRef.current || ("webkitCurrentPlaybackTargetIsWireless" in video && video.webkitCurrentPlaybackTargetIsWireless)) return;
            const file = filesRef.current?.find((entry) => entry.id === media_file_id);
            if (!file) return;
            for (const event of startEvents) video.removeEventListener(event, markStart);
            video.removeEventListener("timeupdate", checkTracks);
            const missing = missingDirectCodec(video, file, resume.audioIndex);
            if (missing) retryFormat(missing);
          };
          for (const event of startEvents) video.addEventListener(event, markStart, { signal: playback.signal });
          video.addEventListener("timeupdate", checkTracks, { signal: playback.signal });
        }

        if (source.kind !== "session") {
          if (source.kind === "direct") {
            keepLinkFresh({
              session: res,
              signal: playback.signal,
              media: video,
              onFailed: fail,
              reopen: resumeStream,
              apply: async (renewed) => swapMediaSource(video, await source.renew(renewed), playback.signal, resume),
            });
          }
          video.src = source.url;
          video.currentTime = effectiveStartMs / 1000;
          setStatusMsg("Playing");
        } else if (res.delivery === "worker_stream") {
          const url = prismClient.playerStreamUrl(res);
          video.crossOrigin = "anonymous";
          watchWorkerFile({
            media: video, url, durationMs: res.duration_ms ?? 0, signal: playback.signal, resume: resumeStream, fail,
            onOutage: (away) => setStatusMsg(away ? "Reconnecting…" : "Playing"),
            onMediaError: () => {
              if (video.error?.code !== MediaError.MEDIA_ERR_DECODE || !video.videoWidth) onMediaError();
            },
          });
          video.src = url;
          video.currentTime = effectiveStartMs / 1000;
          setStatusMsg("Playing");
        } else if (res.delivery === "worker_hls") {
          knownDurationMs = res.duration_ms ?? null;
          await attachWorkerHls({
            media: video, session: res, positionMs: effectiveStartMs,
            signal: playback.signal, reopen, retryFormat, retryCappedVideo, resume: resumeStream, fail, onNativeError: onMediaError,
            onOutage: (away) => setStatusMsg(away ? "Reconnecting…" : "Playing (Worker HLS)"),
          });
          if (cancelled) return;
          setStatusMsg("Playing (Worker HLS)");
        }
        attachVideoSubtitles(video, subtitles, {
          onSelection: language => rememberLanguage(series_tracks, "subtitle_language", language),
          onError: message => toast(message, "error"), onSlow: message => toast(message),
          mediaFileId: media_file_id, selectedId: resume.sidecarId, signal: playback.signal,
        });
        reportPlayer({ sessionId: res.session_id, signal: playback.signal, owner, media: video });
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
        if (!knownDurationMs) return;
        posMs = resume.positionMs;
        pct = Math.min(1, posMs / knownDurationMs);
        rate = resume.rate;
      } else {
        const video = element;
        if (!video || video.error || video.readyState < 1 || video.seeking) return;
        const durationMs = knownDurationMs || mediaDurationMs(video);
        if (!durationMs) return;
        posMs = Math.round(mediaPositionMs(video));
        pct = Math.min(1, posMs / durationMs);
        rate = video.playbackRate;
      }
      saveProgress(itemId, {
        position_ms: posMs,
        percent_complete: pct,
        playback_rate: rate,
        selected_audio_stream: resume.audioIndex,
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
      playback.abort();
      if (element) {
        element.pause();
        element.removeAttribute("src");
        element.removeAttribute("crossorigin");
        element.load();
      }
      if (mpv) {
        void mpv.destroy();
        setMpvEngine(null);
      }
    };
    // mpvBridge is fixed for the life of the page, so wantMpv covers it.
  }, [itemId, workerId, selection, wantMpv, error, releaseAirPlaySource, openMediaPlayback, reportPlayer]);

  // mpv draws under the webview: clear the page behind the player while it plays.
  useEffect(() => {
    if (!mpvEngine) return;
    document.documentElement.classList.add("prism-native-video");
    return () => document.documentElement.classList.remove("prism-native-video");
  }, [mpvEngine]);

  // Markers detected or edited while this plays (skip buttons, Up Next) take effect at once.
  const markerRevision = useRef(0);
  const refreshMarkers = () => {
    const revision = ++markerRevision.current;
    void prismClient
      .listItemMarkers(itemId)
      .then((markers) => {
        if (revision === markerRevision.current) setSession((current) => current && { ...current, markers });
      })
      .catch(() => {});
  };
  useServerEvent((event) => {
    if (event.type === "markers_updated" && event.item_id === itemId) refreshMarkers();
  }, refreshMarkers);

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
    if (!nextEpisode || !onPlayNext || partyRoom || castingVideo) return;
    if (mpvEngine) {
      return mpvEngine.subscribe((evt) => {
        if (evt.kind === "eof") setUpNextActive(true);
        if (evt.kind === "position") {
          setUpNextActive(creditsStartMs !== null && evt.positionMs >= creditsStartMs);
        }
      });
    }
    if (!videoEl) return;
    const onEnded = () => setUpNextActive(true);
    const onTime = () => {
      setUpNextActive(videoEl.ended || (creditsStartMs !== null && mediaPositionMs(videoEl) >= creditsStartMs));
    };
    videoEl.addEventListener("ended", onEnded);
    videoEl.addEventListener("timeupdate", onTime);
    return () => {
      videoEl.removeEventListener("ended", onEnded);
      videoEl.removeEventListener("timeupdate", onTime);
    };
  }, [nextEpisode, onPlayNext, partyRoom, castingVideo, mpvEngine, videoEl, creditsStartMs]);

  const showUpNext = Boolean(
    nextEpisode && onPlayNext && upNextActive && !upNextDismissed && !partyRoom && !castingVideo,
  );
  const handlePlayNext = useCallback(() => {
    if (!nextEpisode || !onPlayNext) return;
    onPlayNext({ id: nextEpisode.id, title: nextEpisode.title, startPositionMs: 0 });
  }, [nextEpisode, onPlayNext]);

  // AirPlay can supply a playable source while the local browser is waiting for conversion.
  const needsConversion = workerRetry && !casting.airplayActive;
  const local = !error && !wantMpv && !needsConversion && !castingVideo && !partyRoom;
  const autoSkip = !partyRoom && !workerRetry && <AutoSkipToggles prefs={prefs} onChange={updatePrefs} />;
  const info = session && (
    <div className="max-w-64 text-xs text-zinc-400">
      <p className="font-medium text-white">Playback info</p>
      <span data-testid="playback-delivery-badge" data-reason={session.decision_reason}
        data-file-id={session.media_file_id} title={session.decision_reason}>
        {session.delivery === "s3_direct" ? session.encrypted ? "Direct Encrypted S3" : "Direct S3"
          : session.delivery === "worker_hls" ? "Worker HLS" : "Worker Direct Play"}
      </span>
      {!statusMsg.startsWith("Playing") && <p className="break-words">{statusMsg}</p>}
    </div>
  );
  const startParty = async () => {
    if (!session) return;
    setPartyBusy(true);
    try {
      setPartyRoom(await prismClient.createWatchParty({
        item_id: itemId,
        media_file_id: session.media_file_id,
        name: null,
        control_mode: "host_only",
        start_position_ms: currentMs(),
      }));
    } catch (err) {
      toast(err instanceof Error ? err.message : "Could not start a watch party", "error");
    } finally {
      setPartyBusy(false);
    }
  };
  const actions = !partyRoom && (
    <>
      {!error && !workerRetry && session && !mpvEngine && (
        <button type="button" disabled={partyBusy} onClick={startParty}
          data-testid="watch-party-btn" aria-label="Watch together" title="Watch together">
          <Users />
        </button>
      )}
      <button type="button" disabled={partyBusy} onClick={() => {
        useAudioStore.getState().playFromVideoHandoff(itemId, title, currentMs());
        onClose();
      }} data-testid="minimize-to-audio-btn" aria-label="Audio only" title="Audio only">
        <Headphones />
      </button>
    </>
  );
  const header = (
    <header className={cn("prism-video-actions flex items-center text-white",
      local ? "absolute inset-x-0 top-0 bg-linear-to-b from-black/80 to-transparent pb-10 pt-[max(0.375rem,var(--app-inset-top))]"
        : "relative z-40 flex-wrap bg-zinc-950/90 py-1")}
      style={{ paddingLeft: "max(1rem, env(safe-area-inset-left))", paddingRight: "max(.5rem, env(safe-area-inset-right))" }}>
      <h2 className="min-w-0 flex-1 truncate pr-2 text-base font-semibold drop-shadow-md">{title}</h2>
      {!local && <div className="mr-2 hidden md:block">{autoSkip}</div>}
      {!partyRoom && !casting.castState.active && !casting.airplayActive && (
        <VideoTrackControls versions={versions} fileId={selection.fileId ?? session?.media_file_id ?? null}
          audioIndex={audioIndex} native={wantMpv && session?.delivery !== "worker_hls"}
          disabled={casting.castState.busy || partyBusy}
          onSelect={(file, index) => {
            if (index !== null) {
              const tracks = versions.find(version => version.id === file)?.audio_streams;
              rememberAudio(tracks?.find(track => track.index === index)?.language);
            }
            selectTrack(file, index);
          }} />
      )}
      {!local && actions}
      {!error && !partyRoom && session && !mpvEngine && (
        <div className="flex [&_button]:border-0 [&_button]:p-0 [&_button_span]:hidden">
          <CastButtons casting={casting} />
        </div>
      )}
      {!local && info && (
        <details>
          <summary aria-label="Playback info" className="grid size-11 cursor-pointer list-none place-items-center [&::-webkit-details-marker]:hidden">
            <Info />
          </summary>
          <div className="absolute right-3 top-full rounded-xl bg-zinc-950/95 p-4 shadow-lg">{info}</div>
        </details>
      )}
      <button type="button" aria-label="Close player" onClick={onClose} data-testid="close-player-btn">
        <X />
      </button>
    </header>
  );

  return (
    <Sheet
      tone={mpvEngine ? "clear" : "black"}
      className={cn(partyRoom && "prism-watch-room", local && "py-0")}
      aria-label={title}
      onClose={onClose}
      data-testid="video-player-modal"
      data-engine={mpvEngine ? "mpv" : "html5"}
    >
      {!local && header}
      <div className="flex min-h-0 flex-1 flex-col md:flex-row">
        <div className="prism-video-stage relative flex min-h-0 min-w-0 flex-1 items-center justify-center overflow-hidden">
          {error ? (
            <div className="rounded-lg border border-red-900 bg-red-950/60 p-4 text-sm text-red-200 max-w-lg">
              <p role="alert">{error}</p>
              <Button className="mt-3" variant="outline" size="sm"
                onClick={() => selectTrack(selection.fileId, selection.audioIndex)}>
                Retry playback
              </Button>
            </div>
          ) : !mpvEngine && (
            <video
              ref={setVideoNode}
              autoPlay={!partyRoom && !selection.paused && !castingVideo}
              playsInline
              className={cn(
                // WebKit chooses its HLS rendition from the element box, even before the first frame.
                "absolute inset-0 size-full bg-black object-contain",
                (casting.castState.active || needsConversion) && "hidden",
              )}
              data-testid="prism-video-element"
            />
          )}
          {local && (
            <VideoControls
              video={videoEl}
              header={header}
              actions={actions}
              preferences={<>{autoSkip}{info}</>}
              cues={trickplayCues}
              marks={scrubMarks}
              startPositionMs={selection.positionMs}
              onSeekWhileLoading={(positionMs) => setSelection((current) => ({ ...current, positionMs }))}
            />
          )}
          {local && !workerRetry && !statusMsg.startsWith("Playing") && (
            <p role="status" className="pointer-events-none absolute top-[61%] rounded-full bg-black/60 px-3 py-1 text-sm">
              {statusMsg === "Reconnecting…" || statusMsg === "Resuming…" ? statusMsg : "Loading…"}
            </p>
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
            <div className="pointer-events-none absolute inset-x-0 top-[calc(3rem+var(--app-inset-top))] z-10 [&>*]:pointer-events-auto">
              <MpvFallbackNotice error={mpvError} onDismiss={() => setMpvNoticeOpen(false)} />
            </div>
          )}
          {!error && casting.castState.active && <CastActiveBar casting={casting} title={title} />}
          {!error && (
            <div className="pointer-events-none absolute inset-0 flex flex-col justify-end">
              <div className={cn("flex flex-col items-end gap-3 px-6",
                local && "pb-[calc(6rem+env(safe-area-inset-bottom))] max-sm:portrait:pb-[calc(9rem+env(safe-area-inset-bottom))]")}>
                {showUpNext && nextEpisode && (
                  <UpNextOverlay
                    nextEpisode={nextEpisode}
                    onPlayNow={handlePlayNext}
                    onCancel={() => setUpNextDismissed(true)}
                  />
                )}
                <SkipMarkerOverlay
                  player={partyRoom || castingVideo || workerRetry ? null : wantMpv ? mpvEngine : videoEl}
                  markers={session?.markers ?? []}
                  autoSkipIntro={prefs?.auto_skip_intro ?? false}
                  autoSkipCredits={prefs?.auto_skip_credits ?? false}
                />
              </div>
              {mpvEngine && (
                <MpvStage engine={mpvEngine} converted={session?.delivery === "worker_hls"} onAudioSelected={rememberAudio}
                  onSubtitleSelected={language => rememberLanguage(session?.series_tracks, "subtitle_language", language)}
                  trickplayCues={trickplayCues} marks={scrubMarks} />
              )}
            </div>
          )}
        </div>
        {partyRoom && (
          <WatchPartyPanel
            key={partyRoom.id}
            connection={watchParty}
            onClose={onClose}
            video={videoEl}
            onExited={() => {
              videoRef.current?.pause();
              setPartyRoom(null);
            }}
          />
        )}
      </div>
    </Sheet>
  );
}
