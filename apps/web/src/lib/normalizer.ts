import { computeRmsDb, dbToLinear } from "@prism/player";

/** Shared by every player, so the tap that started the first song also lets the next one be heard. */
let shared: AudioContext | null = null;
const byElement = new WeakMap<HTMLAudioElement, AudioNormalizer>();

/**
 * Applies ReplayGain / R128 normalization to an `<audio>` element, and exposes a
 * lightweight `AnalyserNode` tap on the same `AudioContext` for spoken-word skip-silence.
 *
 * On the web (media is same-origin, a decrypted `blob:`, or a CORS-enabled worker/S3 URL) the
 * element is routed through a Web Audio `GainNode`, so quiet tracks can be boosted as well as
 * loud ones attenuated. Native shells that serve decrypted media from a loopback server without
 * CORS cannot be routed through Web Audio (it would output silence), so there the element volume
 * is used instead — attenuation only.
 */
export class AudioNormalizer {
  private gain: GainNode | null = null;
  private analyser: AnalyserNode | null = null;
  private sampleBuf: Float32Array<ArrayBuffer> | null = null;

  private constructor(private readonly el: HTMLAudioElement) {}

  /** The one normalizer of `el`. An element can join an audio graph only once. */
  static for(el: HTMLAudioElement): AudioNormalizer {
    let normalizer = byElement.get(el);
    if (!normalizer) byElement.set(el, normalizer = new AudioNormalizer(el));
    return normalizer;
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
      if (!this.gain) {
        shared ??= new AudioContext();
        const source = shared.createMediaElementSource(this.el);
        this.gain = shared.createGain();
        this.analyser = shared.createAnalyser();
        this.analyser.fftSize = 1024;
        this.sampleBuf = new Float32Array(this.analyser.fftSize);
        source.connect(this.gain).connect(this.analyser).connect(shared.destination);
      }
      this.gain.gain.value = dbToLinear(gainDb);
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

  /** Reads the live RMS loudness in dBFS from the shared Web Audio analyser (`null` when unavailable). */
  readRmsDb(): number | null {
    if (!this.analyser || !this.sampleBuf || shared?.state !== "running") return null;
    this.analyser.getFloatTimeDomainData(this.sampleBuf);
    return computeRmsDb(this.sampleBuf);
  }

  /** Autoplay policy: an AudioContext starts suspended until a user gesture / playback. */
  resume(): void {
    if (shared?.state === "suspended") void shared.resume();
  }
}
