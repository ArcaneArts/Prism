import { useCallback, useEffect, useRef, useState } from "react";
import Hls from "hls.js";
import { Headphones, ShieldCheck, Users, X } from "lucide-react";
import type { PlaybackSessionResponse, WatchPartyRoomDto } from "@prism/api-client";
import {
  cacheFileDecryptionKey,
  fetchAndDecryptDirectS3ToBlobUrl,
} from "@prism/player";
import { Badge, Button, Select, Sheet } from "@prism/ui";
import { forgetAudioResume, useAudioStore } from "../lib/audioStore";
import { useItemDetail } from "../lib/queries";
import { prismClient, useAuthStore } from "../lib/store";
import { useWatchParty } from "../lib/useWatchParty";
import { WatchPartyPanel } from "./WatchPartyPanel";
import { AutoSkipToggles, SkipMarkerOverlay, usePlaybackPreferences } from "./SkipMarkerOverlay";
import { CastActiveBar, CastButtons, useCasting } from "../features/cast";

interface VideoPlayerModalProps {
  itemId: string;
  title: string;
  startPositionMs?: number;
  /** Open the player already inside this Watch Party room (joined via invite code). */
  party?: WatchPartyRoomDto | null;
  onClose: () => void;
}

export function VideoPlayerModal({
  itemId,
  title,
  startPositionMs = 0,
  party = null,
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
  const [statusMsg, setStatusMsg] = useState("Negotiating playback session...");
  const [error, setError] = useState<string | null>(null);
  const { prefs, update: updatePrefs } = usePlaybackPreferences();
  // Multi-version items (1080p / 4K / editions): switching re-negotiates at the current position.
  const [versionFileId, setVersionFileId] = useState<string | null>(null);
  const resumeMsRef = useRef<number | null>(null);
  const detailQuery = useItemDetail(itemId);
  const casting = useCasting({
    itemId,
    mediaFileId: versionFileId ?? session?.media_file_id ?? null,
    mediaEl: videoEl,
    getLocalPositionMs: () => Math.round((videoRef.current?.currentTime ?? 0) * 1000),
    onHandbackPositionMs: (posMs) => {
      if (videoRef.current) videoRef.current.currentTime = posMs / 1000;
    },
  });
  const castingActiveRef = useRef(false);
  castingActiveRef.current = casting.castState.active;
  // A video is now the last thing played: the next launch opens without the audio bar.
  useEffect(() => forgetAudioResume(), []);
  const versions = (detailQuery.data?.files ?? []).filter((f) => f.role === "primary" || f.role === "version");

  useEffect(() => {
    let cancelled = false;
    let hls: Hls | null = null;
    let blobUrlToRevoke: string | null = null;
    let activeSessionId: string | null = null;
    let activeDelivery: string | null = null;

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
          capabilities: {
            video_codecs: ["h264", "vp9", "av1"],
            audio_codecs: ["aac", "opus", "mp3"],
            containers: ["mp4", "webm"],
            supports_s3_direct_decrypt: true,
            max_bitrate_bps: null,
          },
        });
        if (cancelled) return;
        setSession(res);
        activeSessionId = res.session_id;
        activeDelivery = res.delivery;

        const video = videoRef.current;
        if (!video) return;

        if (res.delivery === "s3_direct") {
          if (res.decryption) {
            if (workerId) cacheFileDecryptionKey(workerId, res.decryption);
            setStatusMsg("Streaming & decrypting directly from S3 (AES-256-GCM)...");
            const platform = window.__PRISM_PLATFORM__;
            if (platform?.resolveEncryptedStreamUrl) {
              const localUrl = await platform.resolveEncryptedStreamUrl(
                res.stream_url,
                res.decryption,
                "video/mp4"
              );
              if (cancelled) return;
              video.src = localUrl;
            } else {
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
          if (Hls.isSupported()) {
            hls = new Hls({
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

    const syncInterval = window.setInterval(() => {
      if (castingActiveRef.current) return;
      const video = videoRef.current;
      if (!video || !video.duration || Number.isNaN(video.duration)) return;
      const posMs = Math.round(video.currentTime * 1000);
      const pct = Math.min(1, video.currentTime / video.duration);
      void prismClient.updateProgress(itemId, {
        position_ms: posMs,
        percent_complete: pct,
        playback_rate: video.playbackRate,
        completed: pct >= 0.92,
        selected_audio_stream: null,
        selected_subtitle_stream: null,
      });
    }, 5000);

    return () => {
      cancelled = true;
      window.clearInterval(syncInterval);
      hls?.destroy();
      if (blobUrlToRevoke) URL.revokeObjectURL(blobUrlToRevoke);
      if (activeDelivery === "worker_hls" && activeSessionId) {
        void prismClient.stopTranscode(activeSessionId);
      }
    };
  }, [itemId, startPositionMs, accessToken, workerId, versionFileId]);

  return (
    <Sheet tone="black" onClose={onClose} data-testid="video-player-modal">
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
          <span className="text-xs text-muted-foreground hidden sm:inline">{statusMsg}</span>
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
                resumeMsRef.current = Math.floor((videoRef.current?.currentTime ?? 0) * 1000);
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
          {!partyRoom && session && (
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
                    start_position_ms: Math.floor((videoRef.current?.currentTime ?? 0) * 1000),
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
          {!partyRoom && session && <CastButtons casting={casting} />}
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              const posMs = Math.floor((videoRef.current?.currentTime ?? 0) * 1000);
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
        ) : (
          <video
            ref={setVideoNode}
            controls={!partyRoom && !casting.castState.active}
            autoPlay={!initialPartyRef.current}
            playsInline
            className={casting.castState.active ? "hidden" : "max-h-full max-w-full rounded-lg bg-black shadow-2xl"}
            data-testid="prism-video-element"
          >
            {session?.subtitles.map((sub) => (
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
        {!error && casting.castState.active && <CastActiveBar casting={casting} title={title} />}
        {!error && !casting.castState.active && (
          <SkipMarkerOverlay
            video={videoEl}
            markers={session?.markers ?? []}
            disabled={Boolean(partyRoom)}
            autoSkipIntro={prefs?.auto_skip_intro ?? false}
            autoSkipCredits={prefs?.auto_skip_credits ?? false}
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
