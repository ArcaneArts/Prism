import { useLayoutEffect } from "react";
import { mediaDurationMs, mediaPositionMs } from "@prism/player";
import { audioRemoteCommandTarget } from "../../lib/mobileBridge";
import { installMediaSessionHandlers, publishMediaSession, videoMediaSessionTarget, type VideoTransport } from "../../lib/mediaSession";

/**
 * While a video plays, the Media Session (and through Safari, an AirPlay receiver) shows its title
 * and artwork, and its buttons drive the video. Closing the player hands the session back to
 * Listen.
 */
export function useVideoMediaSession(
  el: HTMLVideoElement | null,
  info: { title: string; subtitle: string | null; artworkUrl: string | null },
  transport: VideoTransport,
) {
  const { title, subtitle, artworkUrl } = info;
  useLayoutEffect(() => {
    if (!el) return;
    installMediaSessionHandlers(videoMediaSessionTarget(el, transport));
    const publish = () =>
      publishMediaSession(transport === "blocked" ? null : {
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
      installMediaSessionHandlers(audioRemoteCommandTarget);
      publishMediaSession(null);
    };
  }, [el, title, subtitle, artworkUrl, transport]);
}
