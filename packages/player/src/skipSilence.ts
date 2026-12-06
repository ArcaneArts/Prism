/**
 * Pure Web Audio silence detection & playback-rate acceleration for spoken-word media
 * (audiobooks & podcasts). Keeps a small hysteresis window so pauses zip past cleanly
 * without choppy clicks on short breaths.
 */

export interface SilenceSkipConfig {
  /** RMS dBFS below which audio is considered silent. */
  readonly enterDb: number;
  /** RMS dBFS above which speech has resumed (hysteresis above `enterDb`). */
  readonly exitDb: number;
  /** Continuous silence duration (ms) before accelerating playback. */
  readonly minSilenceMs: number;
  /** Multiplier applied to the base playback rate during silence. */
  readonly boostFactor: number;
  /** Hard upper cap on effective playback rate during silence. */
  readonly maxBoostRate: number;
}

export const DEFAULT_SILENCE_SKIP_CONFIG: SilenceSkipConfig = {
  enterDb: -36,
  exitDb: -31,
  minSilenceMs: 220,
  boostFactor: 2.2,
  maxBoostRate: 3.5,
};

/** Computes RMS loudness in dBFS from time-domain PCM samples in `[-1, 1]`. */
export function computeRmsDb(samples: ArrayLike<number>): number {
  const len = samples.length;
  if (len === 0) return -Infinity;
  let sumSq = 0;
  for (let i = 0; i < len; i++) {
    const s = samples[i] ?? 0;
    sumSq += s * s;
  }
  const rms = Math.sqrt(sumSq / len);
  if (rms <= 1e-7) return -140;
  return 20 * Math.log10(rms);
}

export class SilenceSkipper {
  private silentForMs = 0;
  private skipping = false;
  private readonly cfg: SilenceSkipConfig;

  constructor(config: Partial<SilenceSkipConfig> = {}) {
    this.cfg = { ...DEFAULT_SILENCE_SKIP_CONFIG, ...config };
  }

  get isSkipping(): boolean {
    return this.skipping;
  }

  reset(): void {
    this.silentForMs = 0;
    this.skipping = false;
  }

  /**
   * Feeds one RMS reading (`rmsDb`) over `deltaMs` and returns the effective playback rate
   * that should be applied to the `<audio>` element.
   */
  step(rmsDb: number, deltaMs: number, baseRate: number, enabled: boolean): number {
    if (!enabled) {
      this.reset();
      return baseRate;
    }
    if (this.skipping) {
      if (rmsDb >= this.cfg.exitDb) {
        this.skipping = false;
        this.silentForMs = 0;
        return baseRate;
      }
      return Math.min(this.cfg.maxBoostRate, Math.max(baseRate, baseRate * this.cfg.boostFactor));
    }
    if (rmsDb <= this.cfg.enterDb) {
      this.silentForMs += Math.max(0, deltaMs);
      if (this.silentForMs >= this.cfg.minSilenceMs) {
        this.skipping = true;
        return Math.min(this.cfg.maxBoostRate, Math.max(baseRate, baseRate * this.cfg.boostFactor));
      }
    } else {
      this.silentForMs = 0;
    }
    return baseRate;
  }
}
