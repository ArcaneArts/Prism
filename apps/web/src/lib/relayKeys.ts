import { relaySigningKey } from "@prism/api-client";

export interface SavedRelay {
  url: string;
  keyId: string;
}

function withKeys<Result>(mode: IDBTransactionMode, action: (keys: IDBObjectStore) => IDBRequest<Result>) {
  return new Promise<Result>((resolve, reject) => {
    const open = indexedDB.open("prism-relay", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const database = open.result;
      try {
        const transaction = database.transaction("keys", mode);
        const request = action(transaction.objectStore("keys"));
        transaction.oncomplete = () => resolve(request.result);
        transaction.onabort = () => reject(transaction.error);
      } catch (error) {
        reject(error);
      } finally {
        database.close();
      }
    };
  });
}

interface SealedKey {
  iv: Uint8Array<ArrayBuffer>;
  ciphertext: ArrayBuffer;
}

async function wrappingKey(token: string, name: string) {
  const encode = new TextEncoder();
  const base = await crypto.subtle.importKey("raw", encode.encode(token), "HKDF", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({
    name: "HKDF", hash: "SHA-256", salt: encode.encode(name), info: encode.encode("prism-relay-v1"),
  }, base, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}

async function save(name: string, token: string, secret: string) {
  const key = await wrappingKey(token, name);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const ciphertext = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, new TextEncoder().encode(secret));
  await withKeys("readwrite", keys => keys.put({ iv, ciphertext }, name));
}

async function load(name: string, token: string) {
  const sealed: SealedKey | undefined = await withKeys("readonly", keys => keys.get(name));
  if (!sealed) return null;
  const key = await wrappingKey(token, name);
  const data = await crypto.subtle.decrypt({ name: "AES-GCM", iv: sealed.iv }, key, sealed.ciphertext);
  return new TextDecoder().decode(data);
}

interface Owner {
  serverUrl: string;
  workerId: string | null;
  user: { id: string } | null;
  refreshToken: string | null;
  relay?: SavedRelay;
}

/** The key ends with the session, unless `kept` says the login stays on this device. */
export function relayCredential(owner: Owner, lifetime: AbortSignal, kept: () => boolean, secret?: string) {
  const { serverUrl, workerId, user, relay, refreshToken } = owner;
  if (!workerId || !user || !refreshToken || !relay) return;
  const name = "relay:" + JSON.stringify([serverUrl, workerId, user.id, relay.url, relay.keyId]);
  const platform = window.__PRISM_PLATFORM__;
  const mobile = platform?.runtime === "mobile" ? platform : null;
  // Newest first. Another tab may already have sealed the key for a later refresh.
  const tokens = [refreshToken];
  const unseal = async () => {
    for (const token of [...tokens]) {
      const saved = await load(name, token).catch(() => null);
      if (saved) return saved;
    }
    return null;
  };
  const read = async () => {
    lifetime.throwIfAborted();
    if (secret) return secret;
    const saved = await (mobile ? mobile.getSecret(name).catch(() => null) : unseal());
    lifetime.throwIfAborted();
    if (!saved) throw new Error("Sign in directly to reconnect this device to the relay.");
    secret = saved;
    return saved;
  };
  let pending = Promise.resolve();
  const persist = (token: string) => {
    pending = pending.then(async () => {
      const raw = await read();
      lifetime.throwIfAborted();
      if (mobile) await mobile.setSecret(name, raw);
      else await save(name, token, raw);
    }).catch(() => {});
  };
  if (secret) persist(refreshToken);
  lifetime.addEventListener("abort", () => {
    secret = undefined;
    if (kept()) return;
    void pending.then(async () => {
      if (mobile) await mobile.deleteSecret(name);
      else await withKeys("readwrite", keys => keys.delete(name));
    }).catch(() => {});
  }, { once: true });
  return {
    signingKey: async () => relaySigningKey(await read()),
    rotate: (token: string) => {
      if (mobile) return;
      if (!secret) tokens.unshift(token);
      persist(token);
    },
    /** Resolves once the key opens with the newest token. */
    saved: () => pending,
  };
}
