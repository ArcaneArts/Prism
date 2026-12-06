import { useCallback, useEffect, useRef, useState } from "react";
import { errorText, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";
import {
  ensureCastFramework,
  hasWebKitAirPlay,
  type CastContext,
  type CastMessageListener,
  type CastSession,
  type ChromeCastNamespace,
  type RemotePlayer,
  type RemotePlayerController,
  type WebKitMediaElement,
} from "./castSdk";
import {
  PRISM_CAST_NAMESPACE,
  buildCastTracks,
  parseReceiverMessage,
  type CastSubtitleChoice,
  type ReceiverStatus,
} from "./castTracks";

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

function isLocalOnlyUrl(src: string): boolean {
  return src.startsWith("blob:") || src.startsWith("http://127.0.0.1:") || src.startsWith("http://localhost:");
}

export function useCasting(opts: {
  itemId: string | null;
  mediaFileId?: string | null;
  mediaEl: HTMLMediaElement | null;
  getLocalPositionMs: () => number;
  onHandbackPositionMs?: (posMs: number) => void;
}) {
  const { itemId, mediaFileId, mediaEl, getLocalPositionMs, onHandbackPositionMs } = opts;
  const getLocalPosRef = useRef(getLocalPositionMs);
  getLocalPosRef.current = getLocalPositionMs;
  const onHandbackRef = useRef(onHandbackPositionMs);
  onHandbackRef.current = onHandbackPositionMs;
  const [airplaySupported, setAirplaySupported] = useState(false);
  const [airplayActive, setAirplayActive] = useState(false);
  const [castState, setCastState] = useState<CastState>(IDLE_CAST);

  const airplayLinkRef = useRef<string | null>(null);
  const previousLocalSrcRef = useRef<string | null>(null);
  const castLinkIdRef = useRef<string | null>(null);
  const remoteRef = useRef<{
    player: RemotePlayer;
    controller: RemotePlayerController;
    session: CastSession;
    cc: ChromeCastNamespace;
  } | null>(null);
  const cleanupCastRef = useRef<(() => void) | null>(null);
  const lastCastPosMsRef = useRef<number>(0);

  const pushProgress = useCallback(
    (posSec: number, durSec: number) => {
      if (!itemId || !Number.isFinite(posSec) || durSec <= 0) return;
      const posMs = Math.max(0, Math.round(posSec * 1000));
      const pct = Math.min(1, posSec / durSec);
      void prismClient.updateProgress(itemId, {
        position_ms: posMs,
        percent_complete: pct,
        playback_rate: 1,
        completed: pct >= 0.92,
        selected_audio_stream: null,
        selected_subtitle_stream: null,
      });
    },
    [itemId],
  );

  // Detect WebKit AirPlay support and swap local-only sources (blob:/loopback) to a signed worker
  // URL while wireless playback is active so an Apple TV receiver can fetch the stream.
  useEffect(() => {
    setAirplaySupported(hasWebKitAirPlay(mediaEl));
    if (!mediaEl || !hasWebKitAirPlay(mediaEl)) {
      setAirplayActive(false);
      return;
    }
    const wk = mediaEl as WebKitMediaElement;
    const onWirelessChanged = () => {
      const wireless = Boolean(wk.webkitCurrentPlaybackTargetIsWireless);
      setAirplayActive(wireless);
      if (wireless && itemId && isLocalOnlyUrl(wk.currentSrc || wk.src)) {
        const resumeSec = wk.currentTime || getLocalPosRef.current() / 1000;
        previousLocalSrcRef.current = wk.src;
        void prismClient
          .createCastLink({ item_id: itemId, media_file_id: mediaFileId ?? null, receiver: "airplay" })
          .then((link) => {
            airplayLinkRef.current = link.id;
            wk.src = link.url;
            if (resumeSec > 0) wk.currentTime = resumeSec;
            void wk.play().catch(() => {});
          })
          .catch((err) => toast(errorText(err), "error"));
      } else if (!wireless && airplayLinkRef.current) {
        const id = airplayLinkRef.current;
        airplayLinkRef.current = null;
        void prismClient.revokeCastLink(id).catch(() => {});
        if (previousLocalSrcRef.current) {
          const resumeSec = wk.currentTime;
          wk.src = previousLocalSrcRef.current;
          previousLocalSrcRef.current = null;
          if (resumeSec > 0) wk.currentTime = resumeSec;
        }
      }
    };
    wk.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", onWirelessChanged);
    return () => {
      wk.removeEventListener("webkitcurrentplaybacktargetiswirelesschanged", onWirelessChanged);
      if (airplayLinkRef.current) {
        void prismClient.revokeCastLink(airplayLinkRef.current).catch(() => {});
        airplayLinkRef.current = null;
      }
    };
  }, [mediaEl, itemId, mediaFileId]);

  const triggerAirPlay = useCallback(() => {
    if (!hasWebKitAirPlay(mediaEl)) return;
    try {
      mediaEl.webkitShowPlaybackTargetPicker?.();
    } catch (err) {
      toast(errorText(err), "error");
    }
  }, [mediaEl]);

  const teardownCast = useCallback((handback: boolean) => {
    cleanupCastRef.current?.();
    cleanupCastRef.current = null;
    remoteRef.current = null;
    const linkId = castLinkIdRef.current;
    castLinkIdRef.current = null;
    if (linkId) {
      void prismClient.revokeCastLink(linkId).catch(() => {});
    }
    if (handback && lastCastPosMsRef.current > 0) {
      onHandbackRef.current?.(lastCastPosMsRef.current);
    }
    setCastState(IDLE_CAST);
  }, []);

  useEffect(() => {
    return () => teardownCast(false);
  }, [itemId, teardownCast]);

  const startChromecast = useCallback(async () => {
    if (!itemId) return;
    setCastState((s) => ({ ...s, busy: true }));
    let session: CastSession | null = null;
    let onMessage: CastMessageListener | null = null;
    try {
      const config = await prismClient.getCastConfig();
      const appId = config.receiver_app_id ?? null;
      const { fw, cc } = await ensureCastFramework(appId);
      const ctx: CastContext = fw.CastContext.getInstance();
      if (!ctx.getCurrentSession()) {
        await ctx.requestSession();
      }
      session = ctx.getCurrentSession();
      if (!session) {
        setCastState(IDLE_CAST);
        return;
      }
      const castSession = session;
      // Prism's receiver says where it reads the media from (and why it fell back); listen before
      // LOAD so the first status isn't missed.
      onMessage = (_ns, raw) => {
        const status = parseReceiverMessage(raw);
        if (status) setCastState((prev) => ({ ...prev, receiverStatus: status }));
      };
      if (appId) castSession.addMessageListener(PRISM_CAST_NAMESPACE, onMessage);

      const startMs = getLocalPosRef.current();
      mediaEl?.pause();

      const link = await prismClient.createCastLink({
        item_id: itemId,
        media_file_id: mediaFileId ?? null,
        receiver: "chromecast",
        custom_receiver: Boolean(appId),
      });
      castLinkIdRef.current = link.id;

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
      const effectiveStartMs = startMs > 0 ? startMs : (link.start_ms ?? 0);
      loadReq.currentTime = effectiveStartMs / 1000;
      if (subs.activeTrackId !== null) loadReq.activeTrackIds = [subs.activeTrackId];
      await castSession.loadMedia(loadReq);

      const player = new fw.RemotePlayer();
      const controller = new fw.RemotePlayerController(player);
      remoteRef.current = { player, controller, session: castSession, cc };
      const receiverName = castSession.getReceiverFriendlyName() || "Chromecast";
      const initialDur = player.duration > 0 ? player.duration : (link.duration_ms ?? 0) / 1000;
      const initialPos = player.currentTime > 0 ? player.currentTime : loadReq.currentTime;
      lastCastPosMsRef.current = Math.round(initialPos * 1000);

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
        if (!player.isConnected) {
          pushProgress(lastCastPosMsRef.current / 1000, initialDur);
          teardownCast(true);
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
        pushProgress(player.currentTime, player.duration > 0 ? player.duration : initialDur);
      };

      const onSessionState = (ev: { sessionState?: string }) => {
        if (ev.sessionState === fw.SessionState.SESSION_ENDED) {
          pushProgress(lastCastPosMsRef.current / 1000, initialDur);
          teardownCast(true);
        }
      };

      controller.addEventListener(fw.RemotePlayerEventType.CURRENT_TIME_CHANGED, syncFromRemote);
      controller.addEventListener(fw.RemotePlayerEventType.DURATION_CHANGED, syncFromRemote);
      controller.addEventListener(fw.RemotePlayerEventType.IS_PAUSED_CHANGED, onPausedChanged);
      controller.addEventListener(fw.RemotePlayerEventType.IS_CONNECTED_CHANGED, syncFromRemote);
      ctx.addEventListener(fw.CastContextEventType.SESSION_STATE_CHANGED, onSessionState);

      const timer = window.setInterval(() => {
        if (!player.isConnected) return;
        const dur = player.duration > 0 ? player.duration : initialDur;
        lastCastPosMsRef.current = Math.round(player.currentTime * 1000);
        pushProgress(player.currentTime, dur);
      }, 5000);

      const listener = onMessage;
      cleanupCastRef.current = () => {
        window.clearInterval(timer);
        if (appId) castSession.removeMessageListener(PRISM_CAST_NAMESPACE, listener);
        controller.removeEventListener(fw.RemotePlayerEventType.CURRENT_TIME_CHANGED, syncFromRemote);
        controller.removeEventListener(fw.RemotePlayerEventType.DURATION_CHANGED, syncFromRemote);
        controller.removeEventListener(fw.RemotePlayerEventType.IS_PAUSED_CHANGED, onPausedChanged);
        controller.removeEventListener(fw.RemotePlayerEventType.IS_CONNECTED_CHANGED, syncFromRemote);
        ctx.removeEventListener(fw.CastContextEventType.SESSION_STATE_CHANGED, onSessionState);
      };
    } catch (err) {
      if (session && onMessage) session.removeMessageListener(PRISM_CAST_NAMESPACE, onMessage);
      const linkId = castLinkIdRef.current;
      castLinkIdRef.current = null;
      if (linkId) void prismClient.revokeCastLink(linkId).catch(() => {});
      setCastState(IDLE_CAST);
      toast(castErrorText(err), "error");
    }
  }, [itemId, mediaFileId, mediaEl, pushProgress, teardownCast]);

  const stopChromecast = useCallback(() => {
    const fw = window.cast?.framework;
    const session = fw?.CastContext.getInstance().getCurrentSession();
    const dur = castState.durationSec;
    pushProgress(lastCastPosMsRef.current / 1000, dur);
    session?.endSession(true);
    teardownCast(true);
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
    airplaySupported,
    airplayActive,
    triggerAirPlay,
    castState,
    startChromecast,
    stopChromecast,
    toggleCastPlayPause,
    seekCastSec,
    setCastSubtitle,
  };
}

export type CastingController = ReturnType<typeof useCasting>;
