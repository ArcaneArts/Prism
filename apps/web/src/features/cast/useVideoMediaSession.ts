import { useEffect } from "react";
import { mediaDurationMs, mediaPositionMs, seekMediaMs } from "@prism/player";
import { audioRemoteCommandTarget } from "../../lib/mobileBridge";
import { installMediaSessionHandlers, publishMediaSession } from "../../lib/mediaSession";

/**
 * While a video plays, the Media Session (and through Safari, an AirPlay receiver) shows its title
 * and artwork, and its buttons drive the video. Closing the player hands the session back to
 * Listen.
 */
export function useVideoMediaSession(
  el: HTMLVideoElement | null,
  info: { title: string; subtitle: string | null; artworkUrl: string | null },
) {
  const { title, subtitle, artworkUrl } = info;
  useEffect(() => {
    if (!el) return;
    const publish = () =>
      publishMediaSession({
        title,
        artist: subtitle,
        album: null,
        artworkUrl,
        playing: !el.paused,
        durationMs: mediaDurationMs(el),
        positionMs: mediaPositionMs(el),
        playbackRate: el.playbackRate,
      });
    const seekTo = (ms: number) => {
      seekMediaMs(el, Math.min(ms, mediaDurationMs(el) ?? ms));
    };
    installMediaSessionHandlers({
      play: () => void el.play().catch(() => {}),
      pause: () => el.pause(),
      toggle: () => (el.paused ? void el.play().catch(() => {}) : el.pause()),
      next: () => {},
      previous: () => {},
      seekBy: (delta) => seekTo(mediaPositionMs(el) + delta),
      seekTo,
      stop: () => el.pause(),
    });
    const events = ["play", "pause", "loadedmetadata", "seeked", "ratechange"] as const;
    events.forEach((e) => el.addEventListener(e, publish));
    publish();
    return () => {
      events.forEach((e) => el.removeEventListener(e, publish));
      installMediaSessionHandlers(audioRemoteCommandTarget);
      publishMediaSession(null);
    };
  }, [el, title, subtitle, artworkUrl]);
}
