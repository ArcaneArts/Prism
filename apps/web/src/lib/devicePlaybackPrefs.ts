export type DevicePlaybackPref = "stereo" | "sdr";
const sessionOnly = new Map<DevicePlaybackPref, boolean>();

export function getDevicePlaybackPref(pref: DevicePlaybackPref): boolean {
  const temporary = sessionOnly.get(pref);
  if (temporary !== undefined) return temporary;
  try {
    return localStorage.getItem(`prism.player.${pref}`) === "on";
  } catch {
    return false;
  }
}

export function setDevicePlaybackPref(pref: DevicePlaybackPref, enabled: boolean): boolean {
  const key = `prism.player.${pref}`;
  try {
    if (enabled) localStorage.setItem(key, "on");
    else localStorage.removeItem(key);
    sessionOnly.delete(pref);
    return true;
  } catch {
    sessionOnly.set(pref, enabled);
    return false;
  }
}
