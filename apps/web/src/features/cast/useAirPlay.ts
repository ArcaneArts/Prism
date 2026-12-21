import { useCallback, useEffect, useRef, useState } from "react";
import type { AudioRouteInfo } from "@prism/player";
import { errorText, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";
import { AirPlayLink, isLocalOnlyUrl, swapSource } from "./airplay";
import { hasWebKitAirPlay, type WebKitMediaElement } from "./castSdk";

export interface AirPlayController {
  /** A picker exists here: WebKit's on the media element, or the iOS shell's route picker. */
  supported: boolean;
  /** Playing on an AirPlay receiver (a WebKit wireless target, or the iOS audio route). */
  active: boolean;
  /** The receiver's name when the iOS shell reports it. */
  routeName: string | null;
  trigger: () => void;
  /**
   * What a player should load for `localUrl`: a signed worker URL while a WebKit wireless target
   * is on and `localUrl` only exists on this device, else `localUrl` itself.
   */
  sourceFor: (itemId: string, mediaFileId: string | null, localUrl: string) => Promise<string>;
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
  enabled?: boolean;
}): AirPlayController {
  const { mediaEl, itemId, mediaFileId, audioStreamIndex, enabled = true } = opts;
  const [webkitWireless, setWebkitWireless] = useState(false);
  const [route, setRoute] = useState<AudioRouteInfo | null>(null);
  const linkRef = useRef<AirPlayLink | null>(null);
  linkRef.current ??= new AirPlayLink(prismClient);
  const wirelessRef = useRef(false);
  // The local source the element should go back to when wireless playback ends.
  const localSrcRef = useRef<string | null>(null);
  const idsRef = useRef({ itemId, mediaFileId, audioStreamIndex });
  idsRef.current = { itemId, mediaFileId, audioStreamIndex };
  const platform = typeof window === "undefined" ? undefined : window.__PRISM_PLATFORM__;
  const nativePicker = enabled && Boolean(platform?.showAudioRoutePicker);

  useEffect(() => {
    const el = enabled ? mediaEl : null;
    if (!el || !hasWebKitAirPlay(el)) {
      setWebkitWireless(false);
      return;
    }
    const wk = el as WebKitMediaElement;
    const link = linkRef.current!;
    const onChange = () => {
      const wireless = Boolean(wk.webkitCurrentPlaybackTargetIsWireless);
      wirelessRef.current = wireless;
      setWebkitWireless(wireless);
      const { itemId: id, mediaFileId: fileId } = idsRef.current;
      const current = wk.currentSrc || wk.src;
      if (wireless && id && isLocalOnlyUrl(current)) {
        localSrcRef.current = current;
        void link
          .sourceFor(id, fileId ?? null, current, idsRef.current.audioStreamIndex)
          .then((url) => swapSource(wk, url, wk.currentTime))
          .catch((err) => toast(errorText(err), "error"));
      } else if (!wireless && link.active) {
        link.revoke();
        if (localSrcRef.current) swapSource(wk, localSrcRef.current, wk.currentTime);
        localSrcRef.current = null;
      }
    };
    wk.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", onChange);
    return () => {
      wk.removeEventListener("webkitcurrentplaybacktargetiswirelesschanged", onChange);
      link.revoke();
      wirelessRef.current = false;
    };
  }, [mediaEl, enabled]);

  // The iOS shell reports where audio goes, including AirPlay picked from Control Center.
  useEffect(() => {
    if (!enabled || !platform?.onAudioRouteChange) return;
    let live = true;
    void platform.getAudioRoute?.().then((r) => live && setRoute(r)).catch(() => {});
    const off = platform.onAudioRouteChange((r) => setRoute(r));
    return () => {
      live = false;
      off();
    };
  }, [enabled, platform]);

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
    localSrcRef.current = localUrl;
    if (!wirelessRef.current) return localUrl;
    return linkRef.current!.sourceFor(id, fileId, localUrl, idsRef.current.audioStreamIndex);
  }, []);

  return {
    supported: nativePicker || (enabled && hasWebKitAirPlay(mediaEl)),
    active: webkitWireless || Boolean(route?.airplay),
    routeName: route?.airplay ? route.name : null,
    trigger,
    sourceFor,
  };
}
