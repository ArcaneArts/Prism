import type { LoudnessDto } from "@prism/api-client";

export type NormalizationMode = "track" | "album" | "off";

/** Headroom kept below 0 dBTP when boosting quiet tracks (ReplayGain clipping prevention). */
export const TRUE_PEAK_CEILING_DBTP = -1;
/** Never boost more than this, whatever the measurement says. */
export const MAX_BOOST_DB = 15;

/**
 * Gain (dB) to apply for a track given its ReplayGain tags / R128 measurement and the user's
 * normalization mode. Album mode falls back to the track gain when no album gain is known.
 * When the true peak is known, a boost is limited so the peak stays below -1 dBTP.
 */
export function normalizationGainDb(loudness: LoudnessDto | null | undefined, mode: NormalizationMode): number {
  if (!loudness || mode === "off") return 0;
  const raw = mode === "album" ? (loudness.album_gain_db ?? loudness.track_gain_db) : loudness.track_gain_db;
  if (raw === null || raw === undefined || !Number.isFinite(raw)) return 0;
  let gain = Math.min(raw, MAX_BOOST_DB);
  const peak = loudness.true_peak_dbtp;
  if (gain > 0 && peak !== null && peak !== undefined && Number.isFinite(peak)) {
    gain = Math.min(gain, Math.max(0, TRUE_PEAK_CEILING_DBTP - peak));
  }
  return Math.round(gain * 100) / 100;
}

export function dbToLinear(db: number): number {
  return Math.pow(10, db / 20);
}
