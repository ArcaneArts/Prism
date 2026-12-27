import { useLayoutEffect } from "react";
import { mediaDurationMs, mediaPositionMs, type PlayerEngine } from "@prism/player";
import { errorText, toast } from "@prism/ui";
import {
  installMediaSessionHandlers, publishMediaSession, videoCommands, videoMediaSessionTarget,
  type MediaSessionInfo, type VideoTransport,
} from "../../lib/mediaSession";
import { listenForMobileCommands } from "../../lib/mobileBridge";
import { prismClient } from "../../lib/store";

function publishVideo(info: MediaSessionInfo | null) {
  publishMediaSession(info);
  const platform = window.__PRISM_PLATFORM__;
  if (platform?.runtime !== "desktop" && platform?.runtime !== "mobile") return;
  const update = info
    ? platform.updateNowPlaying?.(info.title, info.artist, info.playing, { ...info, video: true })
    : platform.clearNowPlaying?.();
  void update?.catch(() => {});
}

function bindMpv(engine: PlayerEngine, details: Pick<MediaSessionInfo, "title" | "artist" | "artworkUrl">) {
  const info: MediaSessionInfo = {
    ...details, album: null, playing: false, positionMs: 0, durationMs: null, playbackRate: 1,
  };
  const unsubscribe = engine.subscribe((event) => {
    switch (event.kind) {
      case "position": {
        const jumped = Math.abs(info.positionMs - event.positionMs) > 1000;
        info.positionMs = event.positionMs;
        if (info.playing && !jumped) return;
        break;
      }
      case "duration": info.durationMs = event.durationMs; break;
      case "paused": info.playing = !event.paused; break;
      case "rate": info.playbackRate = event.rate; break;
      default: return;
    }
    publishVideo(info);
  });
  const showError = (error: unknown) => toast(errorText(error), "error");
  const release = installMediaSessionHandlers(videoCommands(info, {
    requestPlay: () => void engine.play().catch(showError),
    requestPause: () => void engine.pause().catch(showError),
    requestSeek: (positionMs) => void engine.seek(positionMs).catch(showError),
  }));
  return () => {
    unsubscribe();
    release?.();
    publishVideo(null);
  };
}

/**
 * While a video plays, the Media Session (and through Safari, an AirPlay receiver) shows its title
 * and artwork, and its buttons drive the video. Closing the player hands the session back to
 * Listen.
 */
export function useVideoMediaSession(
  el: HTMLVideoElement | PlayerEngine | null,
  info: { title: string; subtitle: string | null; artworkUrl: string | null },
  transport: VideoTransport,
) {
  const { title, subtitle, artworkUrl } = info;
  const profile = prismClient.profileSignal;
  useLayoutEffect(() => {
    if (!el) return;
    if ("subscribe" in el) {
      if (transport === "solo") return bindMpv(el, { title, artist: subtitle, artworkUrl });
      return;
    }
    const target = videoMediaSessionTarget(el, transport);
    const release = installMediaSessionHandlers(target);
    const releasePhone = transport !== "blocked" ? listenForMobileCommands(profile, target) : undefined;
    const publish = () =>
      publishVideo(transport === "blocked" || profile.aborted ? null : {
        title,
        artist: subtitle,
        album: null,
        artworkUrl,
        playing: !el.paused,
        durationMs: mediaDurationMs(el),
        positionMs: mediaPositionMs(el),
        playbackRate: el.playbackRate,
      });
    const events = ["play", "pause", "loadedmetadata", "seeked", "ratechange"] as const;
    events.forEach((e) => el.addEventListener(e, publish));
    publish();
    return () => {
      events.forEach((e) => el.removeEventListener(e, publish));
      releasePhone?.();
      release?.();
      publishVideo(null);
    };
  }, [el, title, subtitle, artworkUrl, transport, profile]);
}
