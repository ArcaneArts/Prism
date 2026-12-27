/**
 * Browser casting bindings: Safari / WKWebView AirPlay (`webkitShowPlaybackTargetPicker`) and
 * Google's Cast Web Sender SDK. The sender launches Prism's own receiver when the worker has a
 * receiver app ID configured, and Google's Default Media Receiver otherwise.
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

export interface CastTrack {
  trackId: number;
  type: string;
  trackContentId?: string;
  trackContentType?: string;
  subtype?: string;
  name?: string;
  language?: string;
}

export interface CastMediaInfo {
  contentId: string;
  contentType: string;
  streamType?: string;
  metadata?: CastGenericMetadata;
  duration?: number;
  tracks?: CastTrack[];
}

export interface CastLoadRequest {
  media: CastMediaInfo;
  autoplay: boolean;
  currentTime: number;
  activeTrackIds?: number[];
}

export interface CastEditTracksInfoRequest {
  activeTrackIds: number[];
}

export interface CastRemoteMedia {
  media: CastMediaInfo;
  getEstimatedTime(): number;
  playerState?: string;
  /** Why an IDLE receiver stopped: FINISHED, ERROR, CANCELLED on the TV, or INTERRUPTED by other media. */
  idleReason?: string | null;
  addUpdateListener(listener: (isAlive: boolean) => void): void;
  removeUpdateListener(listener: (isAlive: boolean) => void): void;
  editTracksInfo(
    request: CastEditTracksInfoRequest,
    onSuccess: () => void,
    onError: (err: { code?: string; description?: string }) => void,
  ): void;
}

export type CastMessageListener = (namespace: string, message: string) => void;

export interface CastSession {
  getReceiverFriendlyName(): string;
  loadMedia(request: CastLoadRequest): Promise<unknown>;
  endSession(stopCasting: boolean): void;
  getMediaSession(): CastRemoteMedia | null;
  addMessageListener(namespace: string, listener: CastMessageListener): void;
  removeMessageListener(namespace: string, listener: CastMessageListener): void;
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
  /** False once the media ended. The time and duration are 0 then. */
  isMediaLoaded: boolean;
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
    Track: new (trackId: number, type: string) => CastTrack;
    TrackType: { TEXT: string };
    TextTrackType: { SUBTITLES: string };
    EditTracksInfoRequest: new (activeTrackIds: number[]) => CastEditTracksInfoRequest;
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
/** The app ID last passed to `setOptions`; `undefined` until the first call. */
let configuredAppId: string | undefined;
let loadingPromise: Promise<{ fw: CastFrameworkNamespace; cc: ChromeCastNamespace }> | null = null;

/** Points the Cast context at `appId`, or the Default Media Receiver when it is null. Calls
 * `setOptions` again only when the receiver changes. */
function configure(fw: CastFrameworkNamespace, cc: ChromeCastNamespace, appId: string | null) {
  const receiver = appId ?? cc.media.DEFAULT_MEDIA_RECEIVER_APP_ID;
  if (configuredAppId === receiver) return;
  configuredAppId = receiver;
  fw.CastContext.getInstance().setOptions({
    receiverApplicationId: receiver,
    autoJoinPolicy: cc.AutoJoinPolicy.ORIGIN_SCOPED,
  });
}

/** Loads the Cast Web Sender SDK when requested (or reuses an injected mock) and points it at
 * `appId` (Prism's receiver) or, when that is null, the Default Media Receiver. */
export function ensureCastFramework(
  appId: string | null = null,
): Promise<{ fw: CastFrameworkNamespace; cc: ChromeCastNamespace }> {
  const existingFw = window.cast?.framework;
  const existingCc = window.chrome?.cast;
  if (existingFw && existingCc) {
    configure(existingFw, existingCc, appId);
    return Promise.resolve({ fw: existingFw, cc: existingCc });
  }
  if (loadingPromise) return loadingPromise.then((sdk) => (configure(sdk.fw, sdk.cc, appId), sdk));

  loadingPromise = new Promise((resolve, reject) => {
    const finish = (ok: boolean) => {
      const fw = window.cast?.framework;
      const cc = window.chrome?.cast;
      if (ok && fw && cc) {
        configure(fw, cc, appId);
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
  configuredAppId = undefined;
  loadingPromise = null;
}
