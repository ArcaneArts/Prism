import { deviceId } from "../../lib/ids";

declare global {
  interface Window {
    /** Set by the Android TV Leanback activity to select the 10-foot layout. */
    __PRISM_TV__?: boolean;
  }
}

const TV_DEVICE_KEY = "prism_tv_device_id";

/** True when running inside the Android TV Leanback shell or opened with `?tv=1`. */
export function isTvMode(): boolean {
  if (window.__PRISM_TV__) return true;
  if (/PrismAndroidTV/i.test(navigator.userAgent)) return true;
  try {
    return new URLSearchParams(window.location.search).get("tv") === "1";
  } catch {
    return false;
  }
}

/** Reads `?link=1` or `?link_code=KJ4M-T7QX` from the initial URL so QR scans open the link dialog. */
export function readInitialLinkParams(): { open: boolean; code: string } {
  try {
    const params = new URLSearchParams(window.location.search);
    const rawCode = params.get("link_code")?.trim() ?? "";
    const open = rawCode.length > 0 || params.get("link") === "1";
    return { open, code: formatUserCodeInput(rawCode) };
  } catch {
    return { open: false, code: "" };
  }
}

export function clearLinkParamsFromUrl(): void {
  try {
    const url = new URL(window.location.href);
    url.searchParams.delete("link");
    url.searchParams.delete("link_code");
    window.history.replaceState({}, "", `${url.pathname}${url.search}${url.hash}`);
  } catch {
    // ignore
  }
}

/** Formats alphanumeric input into `XXXX-XXXX`. */
export function formatUserCodeInput(raw: string): string {
  const clean = raw
    .replace(/[^a-zA-Z0-9]/g, "")
    .toUpperCase()
    .slice(0, 8);
  if (clean.length <= 4) return clean;
  return `${clean.slice(0, 4)}-${clean.slice(4)}`;
}

export function tvDeviceId(): string {
  return deviceId(TV_DEVICE_KEY, "tv-");
}

export function tvPlatformName(): { platform: string; deviceName: string } {
  if (window.__PRISM_TV__ || /PrismAndroidTV/i.test(navigator.userAgent)) {
    return { platform: "android_tv", deviceName: "Android TV" };
  }
  return { platform: "web_tv", deviceName: "Prism TV" };
}

/** For what just appeared on a TV (as a `ref`): the remote's OK button should press it. */
export function focusOnTv(button: HTMLButtonElement | null) {
  if (document.documentElement.dataset.tv === "true") button?.focus();
}
