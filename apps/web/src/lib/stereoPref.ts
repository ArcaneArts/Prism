const KEY = "prism.player.stereo";
let sessionOnly: boolean | undefined;

export function getStereoPref(): boolean {
  if (sessionOnly !== undefined) return sessionOnly;
  try {
    return localStorage.getItem(KEY) === "on";
  } catch {
    return false;
  }
}

export function setStereoPref(enabled: boolean): boolean {
  try {
    if (enabled) localStorage.setItem(KEY, "on");
    else localStorage.removeItem(KEY);
    sessionOnly = undefined;
    return true;
  } catch {
    sessionOnly = enabled;
    return false;
  }
}
