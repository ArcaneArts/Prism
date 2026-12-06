/**
 * Browser casting bindings: Safari / WKWebView AirPlay (`webkitShowPlaybackTargetPicker`) and
 * Google's Cast Web Sender SDK (Default Media Receiver).
 */

export interface WebKitMediaElement extends HTMLMediaElement {
  webkitShowPlaybackTargetPicker?: () => void;
  webkitCurrentPlaybackTargetIsWireless?: boolean;
}

export function hasWebKitAirPlay(el: HTMLMediaElement | null): el is WebKitMediaElement {
  return Boolean(el && typeof (el as WebKitMediaElement).webkitShowPlaybackTargetPicker === "function");
}

export interface CastImage {
  url: string;
}

export interface CastGenericMetadata {
  metadataType?: number;
  title?: string;
  subtitle?: string;
  images?: CastImage[];
}

export interface CastMediaInfo {
  contentId: string;
  contentType: string;
  streamType?: string;
  metadata?: CastGenericMetadata;
  duration?: number;
}

export interface CastLoadRequest {
  media: CastMediaInfo;
  autoplay: boolean;
  currentTime: number;
}

export interface CastSession {
  getReceiverFriendlyName(): string;
  loadMedia(request: CastLoadRequest): Promise<unknown>;
  endSession(stopCasting: boolean): void;
}

export interface CastContext {
  setOptions(opts: { receiverApplicationId: string; autoJoinPolicy: string }): void;
  requestSession(): Promise<void>;
  getCurrentSession(): CastSession | null;
  addEventListener(type: string, handler: (event: { sessionState?: string }) => void): void;
  removeEventListener(type: string, handler: (event: { sessionState?: string }) => void): void;
}

export interface RemotePlayer {
  isConnected: boolean;
  isPaused: boolean;
  currentTime: number;
  duration: number;
}

export interface RemotePlayerController {
  playOrPause(): void;
  seek(): void;
  addEventListener(type: string, handler: () => void): void;
  removeEventListener(type: string, handler: () => void): void;
}

export interface CastFrameworkNamespace {
  CastContext: { getInstance(): CastContext };
  CastContextEventType: { SESSION_STATE_CHANGED: string };
  SessionState: { SESSION_ENDED: string };
  RemotePlayer: new () => RemotePlayer;
  RemotePlayerController: new (player: RemotePlayer) => RemotePlayerController;
  RemotePlayerEventType: {
    IS_CONNECTED_CHANGED: string;
    IS_PAUSED_CHANGED: string;
    CURRENT_TIME_CHANGED: string;
    DURATION_CHANGED: string;
  };
}

export interface ChromeCastNamespace {
  AutoJoinPolicy: { ORIGIN_SCOPED: string };
  Image: new (url: string) => CastImage;
  media: {
    DEFAULT_MEDIA_RECEIVER_APP_ID: string;
    GenericMediaMetadata: new () => CastGenericMetadata;
    MediaInfo: new (contentId: string, contentType: string) => CastMediaInfo;
    LoadRequest: new (mediaInfo: CastMediaInfo) => CastLoadRequest;
  };
}

declare global {
  interface Window {
    __onGCastApiAvailable?: (isAvailable: boolean) => void;
    cast?: { framework?: CastFrameworkNamespace };
    chrome?: { cast?: ChromeCastNamespace };
  }
}

const CAST_SENDER_URL = "https://www.gstatic.com/cv/js/sender/v1/cast_sender.js?loadCastFramework=1";
let configured = false;
let loadingPromise: Promise<{ fw: CastFrameworkNamespace; cc: ChromeCastNamespace }> | null = null;

function configureOnce(fw: CastFrameworkNamespace, cc: ChromeCastNamespace) {
  if (configured) return;
  configured = true;
  fw.CastContext.getInstance().setOptions({
    receiverApplicationId: cc.media.DEFAULT_MEDIA_RECEIVER_APP_ID,
    autoJoinPolicy: cc.AutoJoinPolicy.ORIGIN_SCOPED,
  });
}

/** Loads and configures the Cast Web Sender SDK when requested (or reuses an injected mock). */
export function ensureCastFramework(): Promise<{ fw: CastFrameworkNamespace; cc: ChromeCastNamespace }> {
  const existingFw = window.cast?.framework;
  const existingCc = window.chrome?.cast;
  if (existingFw && existingCc) {
    configureOnce(existingFw, existingCc);
    return Promise.resolve({ fw: existingFw, cc: existingCc });
  }
  if (loadingPromise) return loadingPromise;

  loadingPromise = new Promise((resolve, reject) => {
    const finish = (ok: boolean) => {
      const fw = window.cast?.framework;
      const cc = window.chrome?.cast;
      if (ok && fw && cc) {
        configureOnce(fw, cc);
        resolve({ fw, cc });
      } else {
        loadingPromise = null;
        reject(new Error("Chromecast isn't supported in this browser."));
      }
    };

    const timer = window.setTimeout(() => {
      loadingPromise = null;
      reject(new Error("Could not load the Google Cast sender SDK."));
    }, 8000);

    window.__onGCastApiAvailable = (isAvailable) => {
      window.clearTimeout(timer);
      finish(isAvailable);
    };

    if (!document.querySelector(`script[src="${CAST_SENDER_URL}"]`)) {
      const script = document.createElement("script");
      script.src = CAST_SENDER_URL;
      script.async = true;
      script.onerror = () => {
        window.clearTimeout(timer);
        loadingPromise = null;
        reject(new Error("Could not reach the Google Cast sender SDK."));
      };
      document.head.appendChild(script);
    }
  });

  return loadingPromise;
}

/** Test / logout helper so fresh contexts re-run `setOptions`. */
export function resetCastConfigurationForTests() {
  configured = false;
  loadingPromise = null;
}
