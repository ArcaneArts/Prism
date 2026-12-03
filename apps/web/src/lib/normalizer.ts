import { dbToLinear } from "@prism/player";

/**
 * Applies ReplayGain / R128 normalization to the persistent `<audio>` element.
 *
 * On the web (media is same-origin, a decrypted `blob:`, or a CORS-enabled worker/S3 URL) the
 * element is routed through a Web Audio `GainNode`, so quiet tracks can be boosted as well as
 * loud ones attenuated. Native shells that serve decrypted media from a loopback server without
 * CORS cannot be routed through Web Audio (it would output silence), so there the element volume
 * is used instead — attenuation only.
 */
export class AudioNormalizer {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;

  constructor(private readonly el: HTMLAudioElement) {}

  /** Returns a normalizer bound to `el`, replacing (and closing) one bound to an old element. */
  static for(el: HTMLAudioElement, current: AudioNormalizer | null): AudioNormalizer {
    if (current && current.el === el) return current;
    current?.dispose();
    return new AudioNormalizer(el);
  }

  dispose(): void {
    void this.ctx?.close();
    this.ctx = null;
    this.gain = null;
  }

  static canUseWebAudio(): boolean {
    return typeof AudioContext !== "undefined" && !window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl;
  }

  /** Must be called before assigning `src` so cross-origin media is fetched in CORS mode. */
  prepareSource(src: string): void {
    if (!AudioNormalizer.canUseWebAudio()) return;
    if (!src.startsWith("blob:") && !src.startsWith("data:")) {
      this.el.crossOrigin = "anonymous";
    }
  }

  apply(gainDb: number): void {
    let path: "webaudio" | "volume";
    if (AudioNormalizer.canUseWebAudio()) {
      if (!this.ctx) {
        this.ctx = new AudioContext();
        const source = this.ctx.createMediaElementSource(this.el);
        this.gain = this.ctx.createGain();
        source.connect(this.gain).connect(this.ctx.destination);
      }
      this.gain!.gain.value = dbToLinear(gainDb);
      this.el.volume = 1;
      path = "webaudio";
    } else {
      this.el.volume = Math.min(1, dbToLinear(gainDb));
      path = "volume";
    }
    this.el.dataset.normalizationGainDb = String(gainDb);
    this.el.dataset.normalizationPath = path;
    this.el.dataset.normalizationLinear = String(this.gain?.gain.value ?? this.el.volume);
  }

  /** Autoplay policy: an AudioContext starts suspended until a user gesture / playback. */
  resume(): void {
    if (this.ctx && this.ctx.state === "suspended") void this.ctx.resume();
  }
}
