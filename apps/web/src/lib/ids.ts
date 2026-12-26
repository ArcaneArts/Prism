/** A random UUID. Browsers offer `randomUUID` only on secure pages, and a worker on a plain LAN address isn't one. */
export function randomId(): string {
  if (crypto.randomUUID) return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 15) | 64;
  bytes[8] = (bytes[8]! & 63) | 128;
  const hex = Array.from(bytes, (n) => n.toString(16).padStart(2, "0")).join("");
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join("-");
}

/** Every browser on a plain LAN address used to share this one. */
const SHARED_DEVICE_ID = "this-device";
/** Ids that couldn't be saved. They last as long as the page. */
const unsaved = new Map<string, string>();

/** This browser's own device id, kept in local storage under `key`. */
export function deviceId(key: string, prefix = ""): string {
  try {
    const saved = localStorage.getItem(key);
    if (saved && saved !== SHARED_DEVICE_ID) return saved;
    const id = prefix + randomId();
    localStorage.setItem(key, id);
    return id;
  } catch {
    const id = unsaved.get(key) ?? prefix + randomId();
    unsaved.set(key, id);
    return id;
  }
}
