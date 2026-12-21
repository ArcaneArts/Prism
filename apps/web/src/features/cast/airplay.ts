/**
 * AirPlay plumbing that doesn't need React: which sources an Apple TV can't fetch, swapping a
 * media element's source while keeping its place, and the signed cast link that stands in for a
 * local-only source while wireless playback is on.
 */
import type { CastLinkResponse, CreateCastLinkRequest } from "@prism/api-client";

/** `blob:` URLs and loopback decryptors live on this device; an AirPlay receiver can't load them. */
export function isLocalOnlyUrl(src: string): boolean {
  return (
    src.startsWith("blob:") ||
    src.startsWith("http://127.0.0.1:") ||
    src.startsWith("http://localhost:") ||
    src.startsWith("http://[::1]:")
  );
}

/** The bits of a media element `swapSource` touches (an `HTMLMediaElement` in the app). */
export interface SwappableMedia {
  src: string;
  currentTime: number;
  playbackRate: number;
  readyState: number;
  paused: boolean;
  play(): Promise<void>;
  addEventListener(type: "loadedmetadata", fn: () => void, opts?: { once?: boolean }): void;
  removeEventListener(type: "loadedmetadata", fn: () => void): void;
}

/**
 * Points `el` at `url` and puts it back at `resumeSec`, playing again if it was playing. The seek
 * waits for metadata: setting `currentTime` on an element that hasn't loaded is dropped by some
 * engines (WebKit on AirPlay among them).
 */
export function swapSource(el: SwappableMedia, url: string, resumeSec: number): () => void {
  const wasPlaying = !el.paused;
  const rate = el.playbackRate;
  el.src = url;
  const assigned = el.src;
  const resume = () => {
    if (el.src !== assigned) return;
    if (resumeSec > 0) el.currentTime = resumeSec;
    el.playbackRate = rate;
    if (wasPlaying) void el.play().catch(() => {});
  };
  if (el.readyState >= 1) resume();
  else el.addEventListener("loadedmetadata", resume, { once: true });
  return () => el.removeEventListener("loadedmetadata", resume);
}

export interface CastLinkApi {
  createCastLink(req: CreateCastLinkRequest): Promise<CastLinkResponse>;
  revokeCastLink(id: string): Promise<void>;
}

/**
 * The AirPlay cast link for whatever is playing. At most one is alive: minting a new one (the
 * queue moved on) or going back to local playback revokes the old one.
 */
export class AirPlayLink {
  private current:
    | { kind: "pending"; cancel: () => void }
    | { kind: "issued"; id: string; url: string; localUrl: string }
    | null = null;

  constructor(private readonly api: CastLinkApi) {}

  get active(): boolean {
    return this.current?.kind === "issued";
  }

  localSourceFor(url: string): string | null {
    return this.current?.kind === "issued" && this.current.url === url ? this.current.localUrl : null;
  }

  /** The URL to play: a signed worker URL when `localUrl` can't reach the receiver, else `localUrl`. */
  async sourceFor(itemId: string, mediaFileId: string | null, localUrl: string, audioStreamIndex?: number | null): Promise<string> {
    this.revoke();
    if (!isLocalOnlyUrl(localUrl)) return localUrl;
    const request = this.api.createCastLink({
      item_id: itemId, media_file_id: mediaFileId, receiver: "airplay", audio_stream_index: audioStreamIndex,
    });
    return new Promise<string>((resolve, reject) => {
      const cancel = () => resolve(localUrl);
      this.current = { kind: "pending", cancel };
      const pending = this.current;
      void request.then(({ id, url }) => {
        if (this.current !== pending) {
          this.release(id);
          return;
        }
        this.current = { kind: "issued", id, url, localUrl };
        resolve(url);
      }, (error) => {
        if (this.current !== pending) return;
        this.current = null;
        reject(error);
      });
    });
  }

  revoke(): void {
    const current = this.current;
    this.current = null;
    if (current?.kind === "pending") current.cancel();
    if (current?.kind === "issued") this.release(current.id);
  }

  private release(id: string): void {
    void this.api.revokeCastLink(id).catch(() => {});
  }
}
