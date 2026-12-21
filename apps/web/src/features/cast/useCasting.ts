import { useCallback, useEffect, useRef, useState } from "react";
import { errorText, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";
import { useAirPlay, type AirPlayController } from "./useAirPlay";
import {
  ensureCastFramework,
  type CastContext,
  type CastMessageListener,
  type CastSession,
  type ChromeCastNamespace,
  type RemotePlayer,
  type RemotePlayerController,
} from "./castSdk";
import {
  PRISM_CAST_NAMESPACE,
  buildCastTracks,
  parseReceiverMessage,
  type CastSubtitleChoice,
  type ReceiverStatus,
} from "./castTracks";
import { saveProgress } from "../../lib/progressSync";

export interface CastState {
  active: boolean;
  busy: boolean;
  receiverName: string | null;
  paused: boolean;
  positionSec: number;
  durationSec: number;
  /** True when the session runs Prism's own receiver (an app ID is configured). */
  customReceiver: boolean;
  /** The last status Prism's receiver reported; null on the Default Media Receiver. */
  receiverStatus: ReceiverStatus | null;
  subtitles: CastSubtitleChoice[];
  activeSubtitle: number | null;
}

const IDLE_CAST: CastState = {
  active: false,
  busy: false,
  receiverName: null,
  paused: false,
  positionSec: 0,
  durationSec: 0,
  customReceiver: false,
  receiverStatus: null,
  subtitles: [],
  activeSubtitle: null,
};

/** The Cast SDK rejects with `chrome.cast.Error` objects ({ code, description }), not Errors. */
function castErrorText(err: unknown): string {
  if (err && typeof err === "object" && "code" in err && !(err instanceof Error)) {
    const e = err as { code?: string; description?: string | null };
    if (e.code === "cancel") return "Casting was cancelled.";
    return `Cast failed: ${e.description || e.code}`;
  }
  return errorText(err);
}


export function useCasting(opts: {
  itemId: string | null;
  mediaFileId?: string | null;
  audioStreamIndex?: number | null;
  mediaEl: HTMLMediaElement | null;
  getLocalPositionMs: () => number;
  onHandbackPositionMs?: (posMs: number) => void;
  /** An AirPlay controller that outlives this component (Listen's player engine owns one). */
  airplay?: AirPlayController;
}) {
  const { itemId, mediaFileId, audioStreamIndex, mediaEl, getLocalPositionMs, onHandbackPositionMs } = opts;
  const getLocalPosRef = useRef(getLocalPositionMs);
  getLocalPosRef.current = getLocalPositionMs;
  const onHandbackRef = useRef(onHandbackPositionMs);
  onHandbackRef.current = onHandbackPositionMs;
  const [castState, setCastState] = useState<CastState>(IDLE_CAST);

  const castLifetime = useRef<AbortController | null>(null);
  const remoteRef = useRef<{
    player: RemotePlayer;
    controller: RemotePlayerController;
    session: CastSession;
    cc: ChromeCastNamespace;
    initialDur: number;
  } | null>(null);
  const lastCastPosMsRef = useRef<number>(0);

  const pushProgress = useCallback(
    (posSec: number, durSec: number) => {
      if (!itemId || !Number.isFinite(posSec) || durSec <= 0) return;
      const posMs = Math.max(0, Math.round(posSec * 1000));
      const pct = Math.min(1, posSec / durSec);
      saveProgress(itemId, {
        position_ms: posMs,
        percent_complete: pct,
        playback_rate: 1,
        completed: pct >= 0.92,
        selected_audio_stream: audioStreamIndex ?? null,
        selected_subtitle_stream: null,
      });
    },
    [itemId, audioStreamIndex],
  );

  const ownAirplay = useAirPlay({ mediaEl, itemId, mediaFileId, audioStreamIndex, enabled: !opts.airplay });
  const airplay = opts.airplay ?? ownAirplay;

  const teardownCast = useCallback((handback: boolean) => {
    const lifetime = castLifetime.current;
    if (!lifetime) return;
    castLifetime.current = null;
    lifetime.abort();
    const active = remoteRef.current;
    remoteRef.current = null;
    if (handback && active) {
      onHandbackRef.current?.(lastCastPosMsRef.current);
    }
    setCastState(IDLE_CAST);
  }, []);

  useEffect(() => {
    return () => teardownCast(false);
  }, [itemId, mediaFileId, audioStreamIndex, mediaEl, teardownCast]);

  const startChromecast = useCallback(async () => {
    if (!itemId || castLifetime.current) return;
    const lifetime = new AbortController();
    castLifetime.current = lifetime;
    const { signal } = lifetime;
    setCastState((s) => ({ ...s, busy: true }));
    let resumeLocal: (() => void) | null = null;
    const disconnect = () => {
      if (signal.aborted) return;
      const active = remoteRef.current;
      if (active) {
        const duration = active.player.duration > 0 ? active.player.duration : active.initialDur;
        pushProgress(lastCastPosMsRef.current / 1000, duration);
      }
      teardownCast(true);
      if (!active) resumeLocal?.();
    };
    try {
      const config = await prismClient.getCastConfig();
      if (signal.aborted) return;
      const appId = config.receiver_app_id ?? null;
      const { fw, cc } = await ensureCastFramework(appId);
      if (signal.aborted) return;
      const ctx: CastContext = fw.CastContext.getInstance();
      if (!ctx.getCurrentSession()) {
        await ctx.requestSession();
        if (signal.aborted) return;
      }
      const castSession = ctx.getCurrentSession();
      if (!castSession) {
        teardownCast(false);
        return;
      }
      const onSessionState = (event: { sessionState?: string }) => {
        if (event.sessionState === fw.SessionState.SESSION_ENDED) disconnect();
      };
      ctx.addEventListener(fw.CastContextEventType.SESSION_STATE_CHANGED, onSessionState);
      signal.addEventListener("abort", () => {
        ctx.removeEventListener(fw.CastContextEventType.SESSION_STATE_CHANGED, onSessionState);
      });

      const link = await prismClient.createCastLink({
        item_id: itemId,
        media_file_id: mediaFileId ?? null,
        audio_stream_index: audioStreamIndex,
        receiver: "chromecast",
        custom_receiver: Boolean(appId),
      });
      const revoke = () => void prismClient.revokeCastLink(link.id).catch(() => {});
      if (signal.aborted) {
        revoke();
        return;
      }
      signal.addEventListener("abort", revoke);
      if (appId) {
        const onMessage: CastMessageListener = (_namespace, raw) => {
          const status = parseReceiverMessage(raw);
          if (status && !signal.aborted) setCastState((prev) => ({ ...prev, receiverStatus: status }));
        };
        castSession.addMessageListener(PRISM_CAST_NAMESPACE, onMessage);
        signal.addEventListener("abort", () => castSession.removeMessageListener(PRISM_CAST_NAMESPACE, onMessage));
      }

      const mediaInfo = new cc.media.MediaInfo(link.url, link.content_type);
      const meta = new cc.media.GenericMediaMetadata();
      meta.title = link.title;
      if (link.subtitle) meta.subtitle = link.subtitle;
      if (link.poster_url) meta.images = [new cc.Image(link.poster_url)];
      mediaInfo.metadata = meta;
      if (link.duration_ms) mediaInfo.duration = link.duration_ms / 1000;
      const subs = buildCastTracks(link.subtitles ?? [], cc);
      if (subs.tracks.length > 0) mediaInfo.tracks = subs.tracks;

      const loadReq = new cc.media.LoadRequest(mediaInfo);
      loadReq.autoplay = true;
      const startMs = getLocalPosRef.current();
      const effectiveStartMs = startMs > 0 ? startMs : (link.start_ms ?? 0);
      loadReq.currentTime = effectiveStartMs / 1000;
      if (subs.activeTrackId !== null) loadReq.activeTrackIds = [subs.activeTrackId];
      if (mediaEl && !mediaEl.paused) {
        const localSrc = mediaEl.src;
        resumeLocal = () => {
          if (mediaEl.src === localSrc && mediaEl.paused) void mediaEl.play().catch(() => {});
        };
        mediaEl.pause();
      }
      await castSession.loadMedia(loadReq);
      if (signal.aborted) return;

      const player = new fw.RemotePlayer();
      const controller = new fw.RemotePlayerController(player);
      const receiverName = castSession.getReceiverFriendlyName() || "Chromecast";
      const initialDur = player.duration > 0 ? player.duration : (link.duration_ms ?? 0) / 1000;
      const initialPos = player.currentTime > 0 ? player.currentTime : loadReq.currentTime;
      lastCastPosMsRef.current = Math.round(initialPos * 1000);
      remoteRef.current = { player, controller, session: castSession, cc, initialDur };

      setCastState((prev) => ({
        active: true,
        busy: false,
        receiverName,
        paused: Boolean(player.isPaused),
        positionSec: initialPos,
        durationSec: initialDur,
        customReceiver: Boolean(appId),
        receiverStatus: prev.receiverStatus,
        subtitles: subs.choices,
        activeSubtitle: subs.activeTrackId,
      }));

      const syncFromRemote = () => {
        if (signal.aborted) return;
        if (!player.isConnected) {
          disconnect();
          return;
        }
        const dur = player.duration > 0 ? player.duration : initialDur;
        lastCastPosMsRef.current = Math.round(player.currentTime * 1000);
        setCastState((prev) => ({
          ...prev,
          paused: Boolean(player.isPaused),
          positionSec: player.currentTime,
          durationSec: dur,
        }));
      };

      const onPausedChanged = () => {
        syncFromRemote();
        if (!signal.aborted) pushProgress(player.currentTime, player.duration > 0 ? player.duration : initialDur);
      };

      const listen = (event: string, handler: () => void) => {
        controller.addEventListener(event, handler);
        signal.addEventListener("abort", () => controller.removeEventListener(event, handler));
      };
      listen(fw.RemotePlayerEventType.CURRENT_TIME_CHANGED, syncFromRemote);
      listen(fw.RemotePlayerEventType.DURATION_CHANGED, syncFromRemote);
      listen(fw.RemotePlayerEventType.IS_PAUSED_CHANGED, onPausedChanged);
      listen(fw.RemotePlayerEventType.IS_CONNECTED_CHANGED, syncFromRemote);

      const timer = window.setInterval(() => {
        if (!player.isConnected) return;
        const dur = player.duration > 0 ? player.duration : initialDur;
        lastCastPosMsRef.current = Math.round(player.currentTime * 1000);
        pushProgress(player.currentTime, dur);
      }, 5000);

      signal.addEventListener("abort", () => window.clearInterval(timer));
    } catch (err) {
      if (signal.aborted) return;
      disconnect();
      toast(castErrorText(err), "error");
    }
  }, [itemId, mediaFileId, audioStreamIndex, mediaEl, pushProgress, teardownCast]);

  const stopChromecast = useCallback(() => {
    const session = remoteRef.current?.session;
    const dur = castState.durationSec;
    pushProgress(lastCastPosMsRef.current / 1000, dur);
    teardownCast(true);
    session?.endSession(true);
  }, [castState.durationSec, pushProgress, teardownCast]);

  const toggleCastPlayPause = useCallback(() => {
    remoteRef.current?.controller.playOrPause();
  }, []);

  const seekCastSec = useCallback(
    (sec: number) => {
      const rem = remoteRef.current;
      if (!rem) return;
      rem.player.currentTime = Math.max(0, sec);
      rem.controller.seek();
      lastCastPosMsRef.current = Math.round(rem.player.currentTime * 1000);
      setCastState((prev) => ({ ...prev, positionSec: rem.player.currentTime }));
      pushProgress(rem.player.currentTime, castState.durationSec);
    },
    [castState.durationSec, pushProgress],
  );

  const setCastSubtitle = useCallback((trackId: number | null) => {
    const rem = remoteRef.current;
    const media = rem?.session.getMediaSession();
    if (!rem || !media) return;
    const ids = trackId === null ? [] : [trackId];
    media.editTracksInfo(
      new rem.cc.media.EditTracksInfoRequest(ids),
      () => setCastState((prev) => ({ ...prev, activeSubtitle: trackId })),
      (err) => toast(`The TV didn't switch subtitles: ${err.description ?? err.code ?? "unknown error"}`, "error"),
    );
  }, []);

  return {
    airplaySupported: airplay.supported,
    airplayActive: airplay.active,
    airplayRouteName: airplay.routeName,
    triggerAirPlay: airplay.trigger,
    releaseAirPlaySource: airplay.releaseSource,
    castState,
    startChromecast,
    stopChromecast,
    toggleCastPlayPause,
    seekCastSec,
    setCastSubtitle,
  };
}

export type CastingController = ReturnType<typeof useCasting>;
