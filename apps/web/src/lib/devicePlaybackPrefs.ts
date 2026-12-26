export type DevicePlaybackPref = "stereo" | "sdr";
export type QualityScope = "watch" | "listen";

/** Holds what storage refused until the page reloads. */
const sessionOnly = new Map<string, string | null>();

function read(name: string): string | null {
  const temporary = sessionOnly.get(name);
  if (temporary !== undefined) return temporary;
  try {
    return localStorage.getItem(`prism.player.${name}`);
  } catch {
    return null;
  }
}

/** False if the choice only lasts until the page reloads. */
function write(name: string, value: string | null): boolean {
  const key = `prism.player.${name}`;
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
    sessionOnly.delete(name);
    return true;
  } catch {
    sessionOnly.set(name, value);
    return false;
  }
}

export function getDevicePlaybackPref(pref: DevicePlaybackPref): boolean {
  return read(pref) === "on";
}

export function setDevicePlaybackPref(pref: DevicePlaybackPref, enabled: boolean): boolean {
  return write(pref, enabled ? "on" : null);
}

/** The most bits per second this device should stream, or null for the original. */
export function getStreamingLimit(scope: QualityScope): number | null {
  const bps = Number(read(`quality.${scope}`));
  return Number.isSafeInteger(bps) && bps > 0 ? bps : null;
}

export function setStreamingLimit(scope: QualityScope, bps: number | null): boolean {
  return write(`quality.${scope}`, bps === null ? null : String(bps));
}
