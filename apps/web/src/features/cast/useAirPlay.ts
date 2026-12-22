import { useCallback, useEffect, useRef, useState } from "react";
import type { AudioRouteInfo } from "@prism/player";
import { errorText, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";
import { AirPlayLink, isLocalOnlyUrl, playbackPoint, swapSource, type PlaybackPoint } from "./airplay";
import { hasWebKitAirPlay } from "./castSdk";

export interface AirPlayController {
  /** A picker exists here: WebKit's on the media element, or the iOS shell's route picker. */
  supported: boolean;
  /** Playing on an AirPlay receiver (a WebKit wireless target, or the iOS audio route). */
  active: boolean;
  webkitWireless: boolean;
  /** The receiver's name when the iOS shell reports it. */
  routeName: string | null;
  trigger: () => void;
  /**
   * What a player should load for `localUrl`: a signed worker URL while a WebKit wireless target
   * is on and `localUrl` only exists on this device, else `localUrl` itself.
   */
  sourceFor: (itemId: string, mediaFileId: string | null, localUrl: string) => Promise<string>;
  releaseSource: () => void;
}

/**
 * AirPlay for one media element. A WebKit wireless target (Safari, the macOS app) fetches the
 * media itself, so local-only sources (`blob:`, loopback) are swapped for a signed worker URL
 * while it's on, and swapped back, at the same position, when it ends; the link is revoked then.
 * The iOS shell routes audio instead (the phone keeps decoding), so nothing is swapped there.
 */
export function useAirPlay(opts: {
  mediaEl: HTMLMediaElement | null;
  itemId: string | null;
  mediaFileId?: string | null;
  audioStreamIndex?: number | null;
  fallback?: PlaybackPoint;
  onHandback?: (point: PlaybackPoint) => void;
}): AirPlayController {
  const { mediaEl } = opts;
  const [webkitWireless, setWebkitWireless] = useState(false);
  const [route, setRoute] = useState<AudioRouteInfo | null>(null);
  const [link] = useState(() => new AirPlayLink(prismClient));
  const wirelessRef = useRef(false);
  const stopSwap = useRef<ReturnType<typeof swapSource> | null>(null);
  const options = useRef(opts);
  options.current = opts;
  const platform = typeof window === "undefined" ? undefined : window.__PRISM_PLATFORM__;
  const nativePicker = Boolean(platform?.showAudioRoutePicker);

  const releaseSource = useCallback(() => {
    const point = stopSwap.current?.();
    stopSwap.current = null;
    link.revoke();
    return point;
  }, [link]);

  useEffect(() => {
    if (!mediaEl || !hasWebKitAirPlay(mediaEl)) {
      setWebkitWireless(false);
      return;
    }
    const wk = mediaEl;
    const onChange = () => {
      const wireless = Boolean(wk.webkitCurrentPlaybackTargetIsWireless);
      if (wireless === wirelessRef.current) return;
      wirelessRef.current = wireless;
      setWebkitWireless(wireless);
      const { itemId: id, mediaFileId: fileId, audioStreamIndex } = options.current;
      const current = wk.src || wk.currentSrc;
      if (wireless && id && isLocalOnlyUrl(current)) {
        void link
          .sourceFor(id, fileId ?? null, current, audioStreamIndex)
          .then((url) => {
            if (link.localSourceFor(url) !== current) return;
            if (options.current.itemId !== id || (wk.src || wk.currentSrc) !== current) {
              link.revoke();
              return;
            }
            const point = stopSwap.current?.() ?? playbackPoint(wk, options.current.fallback);
            stopSwap.current = swapSource(wk, url, point);
          })
          .catch((err) => toast(errorText(err), "error"));
      } else if (!wireless) {
        const local = link.localSourceFor(current);
        const point = releaseSource() ?? playbackPoint(wk);
        if (local) {
          options.current.onHandback?.(point);
          stopSwap.current = swapSource(wk, local, point);
        }
      }
    };
    wk.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", onChange);
    return () => {
      wk.removeEventListener("webkitcurrentplaybacktargetiswirelesschanged", onChange);
      releaseSource();
      wirelessRef.current = false;
    };
  }, [mediaEl, link, releaseSource]);

  // The iOS shell reports where audio goes, including AirPlay picked from Control Center.
  useEffect(() => {
    if (!platform?.onAudioRouteChange) return;
    let live = true;
    void platform.getAudioRoute?.().then((r) => live && setRoute(r)).catch(() => {});
    const off = platform.onAudioRouteChange((r) => setRoute(r));
    return () => {
      live = false;
      off();
    };
  }, [platform]);

  const trigger = useCallback(() => {
    if (platform?.showAudioRoutePicker) {
      void platform.showAudioRoutePicker().catch((err) => toast(errorText(err), "error"));
      return;
    }
    if (!hasWebKitAirPlay(mediaEl)) return;
    try {
      mediaEl.webkitShowPlaybackTargetPicker?.();
    } catch (err) {
      toast(errorText(err), "error");
    }
  }, [mediaEl, platform]);

  const sourceFor = useCallback(async (id: string, fileId: string | null, localUrl: string) => {
    releaseSource();
    if (!wirelessRef.current) return localUrl;
    return link.sourceFor(id, fileId, localUrl, options.current.audioStreamIndex);
  }, [link, releaseSource]);

  return {
    supported: nativePicker || hasWebKitAirPlay(mediaEl),
    active: webkitWireless || Boolean(route?.airplay),
    webkitWireless,
    routeName: route?.airplay ? route.name : null,
    trigger,
    sourceFor,
    releaseSource,
  };
}
