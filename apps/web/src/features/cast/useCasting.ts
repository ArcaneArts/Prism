import { useCallback, useEffect, useRef, useState } from "react";
import { PrismApiError } from "@prism/api-client";
import { errorText, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";
import type { AirPlayController } from "./useAirPlay";
import {
  ensureCastFramework,
  type CastContext,
  type CastMediaInfo,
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
import { OUTAGE_MS, OUTAGE_RETRY_MS, resumedInVain, unreachable, type Resumed } from "../../lib/workerStream";

/** What follows a title that played to its end on the TV: another one, the same again, or nothing. */
export type AfterCast = "next" | "again" | "stop";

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

/** The worker didn't answer, which may pass. */
const workerAway = (err: unknown) => err instanceof TypeError || (err instanceof PrismApiError && unreachable(err.status));

const changing = (receiverName: string): CastState => ({ ...IDLE_CAST, active: true, busy: true, receiverName });

/** The TV that waits for the next episode. The video player is a new one for each. */
let waitingReceiver: string | null = null;

/**
 * Casts the current title to a Chromecast. While it does, another title, file or soundtrack goes to
 * the TV as well. A stream that ended there is opened again where it was.
 */
export function useCasting(opts: {
  itemId: string | null;
  mediaFileId?: string | null;
  audioStreamIndex?: number | null;
  mediaEl: HTMLMediaElement | null;
  /** The file's place in a title with several files, such as an audiobook. */
  part?: { startMs: number; titleMs: number } | null;
  getLocalPositionMs: () => number;
  onHandbackPositionMs?: (posMs: number) => void;
  onEnded?: () => AfterCast;
  /** The current title can't be opened, so nothing will follow on the TV. */
  failed?: boolean;
  airplay: AirPlayController;
}) {
  const { itemId, mediaFileId, audioStreamIndex, mediaEl, failed = false, airplay } = opts;
  const latest = useRef(opts);
  latest.current = opts;
  const [castState, setCastState] = useState<CastState>(() => waitingReceiver ? changing(waitingReceiver) : IDLE_CAST);
  /** The TV that goes on with this title once its file is known. */
  const following = useRef<string | null>(waitingReceiver);

  const castLifetime = useRef<AbortController | null>(null);
  const remoteRef = useRef<{
    player: RemotePlayer;
    controller: RemotePlayerController;
    session: CastSession;
    cc: ChromeCastNamespace;
    receiverName: string;
  } | null>(null);
  const sessionRef = useRef<CastSession | null>(null);
  const loading = useRef<CastMediaInfo | null>(null);
  const lastCastPosMsRef = useRef<number>(0);
  /** The file's length in seconds, from the TV once it knows. */
  const castLengthRef = useRef(0);

  const pushProgress = useCallback(
    (posSec: number, durSec: number) => {
      if (!itemId || !Number.isFinite(posSec) || durSec <= 0) return;
      const { part } = latest.current;
      const posMs = (part?.startMs ?? 0) + Math.max(0, Math.round(posSec * 1000));
      saveProgress(itemId, {
        position_ms: posMs,
        percent_complete: Math.min(1, posMs / (part?.titleMs || durSec * 1000)),
        playback_rate: 1,
        selected_audio_stream: audioStreamIndex ?? null,
        selected_subtitle_stream: null,
      });
    },
    [itemId, audioStreamIndex],
  );

  const teardownCast = useCallback((handback: boolean) => {
    const lifetime = castLifetime.current;
    if (!lifetime) return;
    castLifetime.current = null;
    loading.current = null;
    lifetime.abort();
    const active = remoteRef.current;
    remoteRef.current = null;
    if (handback) following.current = null;
    if (handback && active) {
      latest.current.onHandbackPositionMs?.((latest.current.part?.startMs ?? 0) + lastCastPosMsRef.current);
    }
    setCastState(IDLE_CAST);
  }, []);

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
      if (active) pushProgress(lastCastPosMsRef.current / 1000, castLengthRef.current);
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
      if (!ctx.getCurrentSession() && !following.current) {
        await ctx.requestSession();
        if (signal.aborted) return;
      }
      const castSession = ctx.getCurrentSession();
      if (!castSession) {
        teardownCast(true);
        return;
      }
      sessionRef.current = castSession;
      const onSessionState = (event: { sessionState?: string }) => {
        if (event.sessionState === fw.SessionState.SESSION_ENDED) disconnect();
      };
      ctx.addEventListener(fw.CastContextEventType.SESSION_STATE_CHANGED, onSessionState);
      signal.addEventListener("abort", () => {
        ctx.removeEventListener(fw.CastContextEventType.SESSION_STATE_CHANGED, onSessionState);
      });

      if (appId) {
        const onMessage: CastMessageListener = (_namespace, raw) => {
          const status = parseReceiverMessage(raw);
          if (status && !signal.aborted) setCastState((prev) => ({ ...prev, receiverStatus: status }));
        };
        castSession.addMessageListener(PRISM_CAST_NAMESPACE, onMessage);
        signal.addEventListener("abort", () => castSession.removeMessageListener(PRISM_CAST_NAMESPACE, onMessage));
      }

      let link: AbortController | undefined;
      signal.addEventListener("abort", () => link?.abort());
      /** Loads the title on the TV with a link of its own. Undefined if casting ended meanwhile. */
      const load = async (positionMs: number) => {
        link?.abort();
        const opened = link = new AbortController();
        const grant = await prismClient.createCastLink({
          item_id: itemId,
          media_file_id: mediaFileId ?? null,
          audio_stream_index: audioStreamIndex,
          receiver: "chromecast",
          custom_receiver: Boolean(appId),
        });
        const revoke = () => void prismClient.revokeCastLink(grant.id).catch(() => {});
        if (opened.signal.aborted || signal.aborted) {
          revoke();
          return;
        }
        opened.signal.addEventListener("abort", revoke);

        const mediaInfo = new cc.media.MediaInfo(grant.url, grant.content_type);
        const meta = new cc.media.GenericMediaMetadata();
        meta.title = grant.title;
        if (grant.subtitle) meta.subtitle = grant.subtitle;
        if (grant.poster_url) meta.images = [new cc.Image(grant.poster_url)];
        mediaInfo.metadata = meta;
        const lengthSec = latest.current.part ? 0 : (grant.duration_ms ?? 0) / 1000;
        if (lengthSec) mediaInfo.duration = lengthSec;
        const subs = buildCastTracks(grant.subtitles ?? [], cc);
        if (subs.tracks.length > 0) mediaInfo.tracks = subs.tracks;

        const request = new cc.media.LoadRequest(mediaInfo);
        request.autoplay = true;
        request.currentTime = positionMs / 1000;
        if (subs.activeTrackId !== null) request.activeTrackIds = [subs.activeTrackId];
        if (mediaEl && !mediaEl.paused) {
          const localSrc = mediaEl.src;
          resumeLocal = () => {
            if (mediaEl.src === localSrc && mediaEl.paused) void mediaEl.play().catch(() => {});
          };
          mediaEl.pause();
        }
        loading.current = mediaInfo;
        try {
          await castSession.loadMedia(request);
        } finally {
          if (loading.current === mediaInfo) loading.current = null;
        }
        if (opened.signal.aborted) return;
        const media = castSession.getMediaSession();
        const onUpdate = () => {
          if (opened.signal.aborted || media?.playerState !== "IDLE") return;
          if (media.idleReason === "FINISHED") finished();
          if (media.idleReason === "ERROR") void reconnect();
          if (media.idleReason === "CANCELLED") disconnect();
        };
        media?.addUpdateListener(onUpdate);
        opened.signal.addEventListener("abort", () => media?.removeUpdateListener(onUpdate));
        lastCastPosMsRef.current = positionMs;
        castLengthRef.current = lengthSec;
        return subs;
      };

      const finished = () => {
        pushProgress(castLengthRef.current, castLengthRef.current);
        waitingReceiver = receiverName;
        const after = latest.current.onEnded?.() ?? "stop";
        if (after === "next") return;
        waitingReceiver = null;
        if (after === "again") {
          void load(0).catch((err) => lost(err));
          return;
        }
        teardownCast(false);
        castSession.endSession(true);
      };

      const lost = (err: unknown) => {
        if (signal.aborted) return;
        disconnect();
        toast(castErrorText(err), "error");
      };

      let resumed: Resumed | undefined;
      /** A long pause, a restarted worker or an old link ends the stream the TV was reading. */
      const reconnect = async () => {
        const positionMs = lastCastPosMsRef.current;
        if (resumedInVain(resumed, positionMs)) return lost(new Error("The TV couldn't go on playing this."));
        resumed = { positionMs, at: Date.now() };
        setCastState((prev) => ({ ...prev, busy: true }));
        const until = Date.now() + OUTAGE_MS;
        while (!signal.aborted) {
          try {
            await load(positionMs);
            if (!signal.aborted) setCastState((prev) => ({ ...prev, busy: false }));
            return;
          } catch (err) {
            if (!workerAway(err) || Date.now() > until) return lost(err);
            await new Promise((resolve) => window.setTimeout(resolve, OUTAGE_RETRY_MS));
          }
        }
      };

      const localMs = Math.max(0, latest.current.getLocalPositionMs() - (latest.current.part?.startMs ?? 0));
      const receiverName = castSession.getReceiverFriendlyName() || "Chromecast";
      const subs = await load(localMs);
      if (!subs || signal.aborted) return;

      const player = new fw.RemotePlayer();
      const controller = new fw.RemotePlayerController(player);
      if (player.duration > 0) castLengthRef.current = player.duration;
      if (player.currentTime > 0) lastCastPosMsRef.current = Math.round(player.currentTime * 1000);
      remoteRef.current = { player, controller, session: castSession, cc, receiverName };
      following.current = null;

      setCastState((prev) => ({
        active: true,
        busy: false,
        receiverName,
        paused: Boolean(player.isPaused),
        positionSec: lastCastPosMsRef.current / 1000,
        durationSec: castLengthRef.current,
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
        if (!player.isMediaLoaded) return;
        if (player.duration > 0) castLengthRef.current = player.duration;
        lastCastPosMsRef.current = Math.round(player.currentTime * 1000);
        setCastState((prev) => ({
          ...prev,
          paused: Boolean(player.isPaused),
          positionSec: player.currentTime,
          durationSec: castLengthRef.current,
        }));
      };

      const onPausedChanged = () => {
        syncFromRemote();
        if (!signal.aborted && player.isMediaLoaded) pushProgress(player.currentTime, castLengthRef.current);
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
        if (!player.isConnected || !player.isMediaLoaded) return;
        lastCastPosMsRef.current = Math.round(player.currentTime * 1000);
        pushProgress(player.currentTime, castLengthRef.current);
      }, 5000);

      signal.addEventListener("abort", () => window.clearInterval(timer));
    } catch (err) {
      if (signal.aborted) return;
      disconnect();
      toast(castErrorText(err), "error");
    }
  }, [itemId, mediaFileId, audioStreamIndex, mediaEl, pushProgress, teardownCast]);

  // Another title, file or soundtrack while casting: the TV goes on with that.
  const start = useRef(startChromecast);
  start.current = startChromecast;
  useEffect(() => {
    if (remoteRef.current) following.current = remoteRef.current.receiverName;
    waitingReceiver = null;
    teardownCast(false);
    if (!following.current) return;
    setCastState(changing(following.current));
    if (itemId && mediaFileId) void start.current();
  }, [itemId, mediaFileId, audioStreamIndex, mediaEl, teardownCast]);
  useEffect(() => {
    if (!failed || !following.current) return;
    following.current = null;
    setCastState(IDLE_CAST);
  }, [failed]);
  useEffect(() => () => teardownCast(false), [teardownCast]);

  const stopChromecast = useCallback(() => {
    if (remoteRef.current) {
      pushProgress(lastCastPosMsRef.current / 1000, castLengthRef.current);
    } else if (loading.current) {
      // The TV can already be playing the next episode before LOAD resolves.
      // A previous title may still be visible to the SDK while it changes over.
      const media = sessionRef.current?.getMediaSession();
      if (media?.media.contentId === loading.current.contentId) {
        const seconds = media.getEstimatedTime();
        if (Number.isFinite(seconds) && seconds >= 0) {
          pushProgress(seconds, loading.current.duration ?? 0);
          latest.current.onHandbackPositionMs?.((latest.current.part?.startMs ?? 0) + Math.round(seconds * 1000));
        }
      }
    }
    following.current = null;
    teardownCast(true);
    setCastState(IDLE_CAST);
    sessionRef.current?.endSession(true);
  }, [pushProgress, teardownCast]);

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
