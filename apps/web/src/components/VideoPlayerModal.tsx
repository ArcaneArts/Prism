import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type Hls from "hls.js";
import { Headphones, ShieldCheck, Users, X } from "lucide-react";
import type { PlaybackSessionResponse, WatchPartyRoomDto } from "@prism/api-client";
import {
  HTML5_CAPABILITIES,
  MPV_CAPABILITIES,
  cacheFileDecryptionKey,
  fetchAndDecryptDirectS3ToBlobUrl,
  findNextEpisode,
  startMpvEngine,
  type PlayerEngine,
} from "@prism/player";
import { Badge, Button, Select, Sheet, type ScrubMark } from "@prism/ui";
import { useAudioStore } from "../lib/audioStore";
import { usePlayerEnginePref } from "../lib/playerEnginePref";
import { useItemChildren, useItemDetail } from "../lib/queries";
import { prismClient, useAuthStore } from "../lib/store";
import { useWatchParty } from "../lib/useWatchParty";
import { WatchPartyPanel } from "./WatchPartyPanel";
import { AutoSkipToggles, SkipMarkerOverlay, usePlaybackPreferences } from "./SkipMarkerOverlay";
import { CastActiveBar, CastButtons, useCasting } from "../features/cast";
import { useVideoMediaSession } from "../features/cast/useVideoMediaSession";
import { MpvFallbackNotice, MpvStage } from "./MpvStage";
import { TrickplayScrubBar, useTrickplayCues } from "./TrickplayPreview";
import { UpNextOverlay } from "./UpNextOverlay";
import { useServerEvent } from "../lib/serverEvents";
import { saveProgress } from "../lib/progressSync";
import { swapMediaSource, useLinkRenewal, type RenewableLink } from "../lib/linkRenewal";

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
  const [session, setSession] = useState<PlaybackSessionResponse | null>(null);
  // An S3-direct link, renewed before it expires so long films and long pauses keep playing.
  const [renewable, setRenewable] = useState<RenewableLink | null>(null);
  useLinkRenewal(renewable, videoEl, (message) => setStatusMsg(`Couldn't renew the stream link: ${message}`));
  const startPausedRef = useRef(startPaused);
  // The header says Paused rather than Playing while the browser's player is paused.
  const [paused, setPaused] = useState(startPaused);
  const [statusMsg, setStatusMsg] = useState("Negotiating playback session...");
  const [error, setError] = useState<string | null>(null);
  const { prefs, update: updatePrefs } = usePlaybackPreferences();
  // Multi-version items (1080p / 4K / editions): switching re-negotiates at the current position.
  const [versionFileId, setVersionFileId] = useState<string | null>(null);
  const resumeMsRef = useRef<number | null>(null);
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
  const currentMs = () =>
    mpvEngineRef.current
      ? mpvClockRef.current.positionMs
      : Math.floor((videoRef.current?.currentTime ?? 0) * 1000);
  const casting = useCasting({
    itemId,
    mediaFileId: versionFileId ?? session?.media_file_id ?? null,
    mediaEl: videoEl,
    getLocalPositionMs: () => currentMs(),
    onHandbackPositionMs: (posMs) => {
      if (videoRef.current) videoRef.current.currentTime = posMs / 1000;
    },
  });
  const posterId = detailQuery.data?.summary.poster_artifact_id ?? null;
  useVideoMediaSession(mpvEngine ? null : videoEl, {
    title,
    subtitle: detailQuery.data?.summary.subtitle ?? null,
    artworkUrl: posterId ? prismClient.absoluteUrl(`/api/v1/artifacts/${posterId}`) : null,
  });
  const castingActiveRef = useRef(false);
  castingActiveRef.current = casting.castState.active;
  const versions = (detailQuery.data?.files ?? []).filter((f) => f.role === "primary" || f.role === "version");

  useEffect(() => {
    let cancelled = false;
    let hls: Hls | null = null;
    let blobUrlToRevoke: string | null = null;
    let activeSessionId: string | null = null;
    let activeDelivery: string | null = null;
    let mpv: PlayerEngine | null = null;
    const useMpv = wantMpv && mpvBridge !== undefined;

    const inParty = Boolean(initialPartyRef.current);
    const effectiveStartMs = inParty ? 0 : (resumeMsRef.current ?? startPositionMs);

    async function boot() {
      try {
        const res = await prismClient.createPlaybackSession({
          item_id: itemId,
          media_file_id: initialPartyRef.current?.media_file_id ?? versionFileId,
          start_position_ms: effectiveStartMs > 0 ? effectiveStartMs : null,
          audio_stream_index: null,
          subtitle_stream_index: null,
          capabilities: useMpv ? MPV_CAPABILITIES : HTML5_CAPABILITIES,
        });
        if (cancelled) return;
        setSession(res);
        activeSessionId = res.session_id;
        activeDelivery = res.delivery;

        if (useMpv) {
          let url: string;
          if (res.delivery === "s3_direct" && res.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, res.decryption);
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
          if (startPausedRef.current) void engine.pause();
          mpvClockRef.current = { positionMs: effectiveStartMs, durationMs: 0 };
          if (res.delivery === "s3_direct") {
            let paused = startPausedRef.current;
            engine.subscribe((evt) => {
              if (evt.kind === "paused") paused = evt.paused;
            });
            setRenewable({
              sessionId: res.session_id,
              expiresAt: res.expires_at ?? null,
              apply: async (renewed) => {
                const resolve = window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
                const next = renewed.decryption && resolve
                  ? await resolve(renewed.stream_url, renewed.decryption, "video/mp4")
                  : renewed.stream_url;
                const wasPaused = paused;
                await engine.load({
                  url: next,
                  startPositionMs: mpvClockRef.current.positionMs,
                  decryption: renewed.decryption,
                });
                if (wasPaused) await engine.pause();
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

        if (res.delivery === "s3_direct") {
          if (res.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, res.decryption);
            setStatusMsg("Streaming & decrypting directly from S3 (AES-256-GCM)...");
            const platform = window.__PRISM_PLATFORM__;
            const resolveLocal = platform?.resolveEncryptedStreamUrl;
            if (resolveLocal) {
              const localUrl = await resolveLocal(
                res.stream_url,
                res.decryption,
                "video/mp4"
              );
              if (cancelled) return;
              video.src = localUrl;
              // The loopback decryptor reads ranges from S3 as it plays: hand it each new link.
              setRenewable({
                sessionId: res.session_id,
                expiresAt: res.expires_at ?? null,
                apply: async (renewed) =>
                  swapMediaSource(video, await resolveLocal(renewed.stream_url, renewed.decryption ?? res.decryption!, "video/mp4")),
              });
            } else {
              // The whole file is decrypted into memory up front: nothing left to renew.
              const blobUrl = await fetchAndDecryptDirectS3ToBlobUrl(
                res.stream_url,
                res.decryption,
                "video/mp4"
              );
              if (cancelled) {
                URL.revokeObjectURL(blobUrl);
                return;
              }
              blobUrlToRevoke = blobUrl;
              video.src = blobUrl;
            }
          } else {
            setStatusMsg("Streaming directly from S3...");
            video.src = res.stream_url;
            setRenewable({
              sessionId: res.session_id,
              expiresAt: res.expires_at ?? null,
              apply: (renewed) => swapMediaSource(video, renewed.stream_url),
            });
          }
          if (effectiveStartMs > 0) {
            video.currentTime = effectiveStartMs / 1000;
          }
          setStatusMsg("Playing");
        } else if (res.delivery === "worker_stream") {
          const url = `${prismClient.absoluteUrl(res.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          video.src = url;
          if (effectiveStartMs > 0) {
            video.currentTime = effectiveStartMs / 1000;
          }
          setStatusMsg("Playing");
        } else if (res.delivery === "worker_hls") {
          const hlsUrl = `${prismClient.absoluteUrl(res.stream_url)}?token=${encodeURIComponent(accessToken ?? "")}`;
          // hls.js loads only for a transcode; direct play never needs it.
          const { default: HlsPlayer } = await import("hls.js");
          if (cancelled) return;
          if (HlsPlayer.isSupported()) {
            hls = new HlsPlayer({
              xhrSetup: (xhr) => {
                if (accessToken) {
                  xhr.setRequestHeader("Authorization", `Bearer ${accessToken}`);
                }
              },
            });
            hls.loadSource(hlsUrl);
            hls.attachMedia(video);
          } else {
            video.src = hlsUrl;
          }
          setStatusMsg("Playing (Worker HLS)");
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : "Playback failed");
        }
      }
    }

    boot();

    const saveSpot = () => {
      if (castingActiveRef.current) return;
      let posMs: number;
      let pct: number;
      let rate = 1;
      if (mpv) {
        const { positionMs, durationMs } = mpvClockRef.current;
        if (!durationMs) return;
        posMs = positionMs;
        pct = Math.min(1, positionMs / durationMs);
      } else {
        const video = videoRef.current;
        if (!video || !video.duration || Number.isNaN(video.duration)) return;
        posMs = Math.round(video.currentTime * 1000);
        pct = Math.min(1, video.currentTime / video.duration);
        rate = video.playbackRate;
      }
      saveProgress(itemId, {
        position_ms: posMs,
        percent_complete: pct,
        playback_rate: rate,
        completed: pct >= 0.92,
        selected_audio_stream: null,
        selected_subtitle_stream: null,
      });
    };
    const syncInterval = window.setInterval(saveSpot, 5000);
    // A reload or a closed tab keeps the exact spot, not the last 5 s tick's.
    window.addEventListener("pagehide", saveSpot);

    return () => {
      cancelled = true;
      setRenewable(null);
      window.clearInterval(syncInterval);
      window.removeEventListener("pagehide", saveSpot);
      hls?.destroy();
      if (mpv) {
        void mpv.destroy();
        setMpvEngine(null);
      }
      if (blobUrlToRevoke) URL.revokeObjectURL(blobUrlToRevoke);
      if (activeDelivery === "worker_hls" && activeSessionId) {
        void prismClient.stopTranscode(activeSessionId);
      }
    };
    // mpvBridge is fixed for the life of the page, so wantMpv covers it.
  }, [itemId, startPositionMs, accessToken, workerId, versionFileId, wantMpv]);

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
      <div className="flex items-center justify-between px-5 py-3 border-b border-zinc-800 bg-zinc-950/90">
        <div className="flex items-center gap-3 min-w-0">
          <h2 className="font-semibold text-sm truncate">{title}</h2>
          {session && (
            <Badge
              variant={session.delivery === "s3_direct" ? "success" : "secondary"}
              data-testid="playback-delivery-badge"
              data-reason={session.decision_reason}
              data-file-id={session.media_file_id}
              title={session.decision_reason}
            >
              {session.delivery === "s3_direct" ? (
                <span className="inline-flex items-center gap-1">
                  <ShieldCheck className="h-3 w-3" />
                  {session.decryption ? "Direct Encrypted S3" : "Direct S3"}
                </span>
              ) : session.delivery === "worker_hls" ? (
                "Worker HLS"
              ) : (
                "Worker Direct Play"
              )}
            </Badge>
          )}
          <span className="text-xs text-muted-foreground hidden sm:inline">
            {paused && !mpvEngine && statusMsg.startsWith("Playing") ? "Paused" : statusMsg}
          </span>
        </div>
        <div className="flex items-center gap-1.5">
          <div className="hidden sm:flex mr-2">
            <AutoSkipToggles prefs={prefs} onChange={updatePrefs} />
          </div>
          {!partyRoom && versions.length > 1 && (
            <Select compact
              aria-label="Version"
              className="w-auto"
              value={versionFileId ?? session?.media_file_id ?? ""}
              onChange={(e) => {
                resumeMsRef.current = currentMs();
                setVersionFileId(e.target.value);
              }}
              data-testid="version-select"
            >
              {versions.map((f) => (
                <option key={f.id} value={f.id} data-testid={`version-option-${f.version_label ?? f.filename}`}>
                  {f.version_label ?? f.filename}
                  {f.height ? ` · ${f.height}p` : ""}
                </option>
              ))}
            </Select>
          )}
          {!partyRoom && session && !mpvEngine && (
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
                  setError(err instanceof Error ? err.message : "Could not start a watch party");
                } finally {
                  setPartyBusy(false);
                }
              }}
              data-testid="watch-party-btn"
            >
              <Users className="h-4 w-4" />
              <span className="hidden sm:inline">Watch together</span>
            </Button>
          )}
          {!partyRoom && session && !mpvEngine && <CastButtons casting={casting} />}
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              const posMs = currentMs();
              useAudioStore.getState().playFromVideoHandoff(itemId, title, posMs);
              onClose();
            }}
            data-testid="minimize-to-audio-btn"
          >
            <Headphones className="h-4 w-4" />
            <span className="hidden sm:inline">Audio only</span>
          </Button>
          <Button variant="ghost" size="icon" onClick={onClose} data-testid="close-player-btn">
            <X className="h-5 w-5" />
          </Button>
        </div>
      </div>

      <div className="flex-1 min-h-0 flex flex-col md:flex-row">
      <div className="flex-1 min-h-0 flex items-center justify-center p-4 relative">
        {error ? (
          <div className="rounded-lg border border-red-900 bg-red-950/60 p-4 text-sm text-red-200 max-w-lg">
            {error}
          </div>
        ) : mpvEngine ? (
          <MpvStage engine={mpvEngine} trickplayCues={trickplayCues} marks={scrubMarks} />
        ) : (
          <video
            ref={setVideoNode}
            controls={!partyRoom && !casting.castState.active}
            autoPlay={!initialPartyRef.current && !startPausedRef.current}
            onPlay={() => setPaused(false)}
            onPause={() => setPaused(true)}
            playsInline
            className={casting.castState.active ? "hidden" : "max-h-full max-w-full rounded-lg bg-black shadow-2xl"}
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
        {!error && mpvError && mpvNoticeOpen && (
          <MpvFallbackNotice error={mpvError} onDismiss={() => setMpvNoticeOpen(false)} />
        )}
        {!error && casting.castState.active && <CastActiveBar casting={casting} title={title} />}
        {!error && !casting.castState.active && !mpvEngine && !partyRoom && (
          <TrickplayScrubBar video={videoEl} cues={trickplayCues} marks={scrubMarks} />
        )}
        {!error && !casting.castState.active && !mpvEngine && (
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
