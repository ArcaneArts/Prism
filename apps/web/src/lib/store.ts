import { create } from "zustand";
import { PrismApiError, PrismClient, tokenExpired, type AuthResponse, type UserDto } from "@prism/api-client";
import type { PlatformAdapter } from "@prism/player";
import { refreshTurn } from "./refreshTurn";
import { relayCredential, type SavedRelay } from "./relayKeys";

declare global {
  interface Window {
    __PRISM_PLATFORM__?: PlatformAdapter;
    __PRISM_DEFAULT_API_URL__?: string;
  }
}

export const SESSION_KEY = "prism_session_v1";

interface PersistedSession {
  /** Shared by tabs of one login, stable across refreshes. Never a credential. */
  loginId?: string;
  serverUrl: string;
  accessToken: string | null;
  refreshToken: string | null;
  workerId: string | null;
  user: UserDto | null;
  relay?: SavedRelay;
}

function readSaved(): PersistedSession | null {
  try {
    const raw = localStorage.getItem(SESSION_KEY);
    return raw ? (JSON.parse(raw) as PersistedSession) : null;
  } catch {
    return null;
  }
}

function loadPersisted(): PersistedSession {
  const saved = readSaved();
  if (saved) return saved;
  const defaultUrl =
    window.__PRISM_DEFAULT_API_URL__ ??
    (window.location.protocol.startsWith("http") ? window.location.origin : "http://127.0.0.1:8420");
  return signedOut(defaultUrl, null);
}

function signedOut(serverUrl: string, workerId: string | null): PersistedSession {
  return { serverUrl, workerId, accessToken: null, refreshToken: null, user: null };
}

/** The last write failed, so what is saved is older than what this tab holds. */
let unsaved = false;

function saveSession(session: PersistedSession): void {
  try {
    localStorage.setItem(SESSION_KEY, JSON.stringify(session));
    unsaved = false;
  } catch {
    unsaved = true;
  }
  useAuthStore.setState({ relay: undefined, loginId: undefined, ...session });
}

function credentials(auth: AuthResponse, workerId: string | undefined, relay?: SavedRelay): PersistedSession {
  const current = useAuthStore.getState();
  return {
    loginId: current.loginId,
    serverUrl: current.serverUrl,
    accessToken: auth.access_token,
    refreshToken: auth.refresh_token,
    workerId: workerId ?? current.workerId,
    user: auth.user,
    relay,
  };
}

function clearPrivateData(): void {
  clearLegacyFileKeys();
  void window.__PRISM_PLATFORM__?.onLogout?.().catch(() => {});
}

interface AuthState extends PersistedSession {
  setServerUrl: (url: string) => void;
  setAuth: (auth: AuthResponse, workerId?: string) => void;
  /** The signed-in user changed (their name, picture or color). */
  setUser: (user: UserDto) => void;
  clearAuth: () => void;
  signOut: () => Promise<void>;
}

function clearLegacyFileKeys(): void {
  try {
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith("prism_file_key:")) localStorage.removeItem(key);
    }
  } catch {
    return;
  }
}

clearLegacyFileKeys();
const initial = loadPersisted();

function connectRelay(owner: PersistedSession, raw?: string) {
  const relay = owner.relay;
  if (typeof relay?.url !== "string" || typeof relay.keyId !== "string") return;
  const lifetime = prismClient.sessionSignal;
  const credential = relayCredential(owner, lifetime, raw);
  if (!credential) return;
  prismClient.setRelayConfig(relay.url, relay.keyId, credential.signingKey);
  const unsubscribe = useAuthStore.subscribe(({ refreshToken }, previous) => {
    if (refreshToken && refreshToken !== previous.refreshToken && refreshToken !== owner.refreshToken) {
      credential.rotate(refreshToken);
    }
  });
  lifetime.addEventListener("abort", () => unsubscribe(), { once: true });
}

export const useAuthStore = create<AuthState>((_set, get) => ({
  ...initial,
  setServerUrl: (serverUrl) => {
    const clean = serverUrl.replace(/\/+$/, "");
    if (clean === get().serverUrl) return;
    prismClient.setBaseUrl(clean);
    if (get().user) clearPrivateData();
    saveSession(signedOut(clean, null));
  },
  setAuth: (auth, workerId) => {
    prismClient.resetSession();
    const link = auth.relay_linkage;
    const session = credentials(auth, workerId ?? link?.worker_id);
    session.loginId = crypto.getRandomValues(new Uint32Array(4)).join("-");
    if (link && (!workerId || link.worker_id === workerId)) {
      session.relay = { url: link.relay_url, keyId: link.key_id };
      connectRelay(session, link.linkage_key);
    }
    saveSession(session);
  },
  setUser: (user) => {
    followSavedSession();
    if (get().user?.id !== user.id) return;
    const { loginId, serverUrl, accessToken, refreshToken, workerId, relay } = get();
    saveSession({ loginId, serverUrl, accessToken, refreshToken, workerId, user, relay });
  },
  clearAuth: () => {
    prismClient.resetSession();
    clearPrivateData();
    saveSession(signedOut(get().serverUrl, get().workerId));
  },
  signOut: async () => {
    const session = prismClient.sessionSignal;
    // Stop in-flight profile work immediately, even if the worker is unreachable.
    prismClient.invalidateProfile();
    await prismClient.logout().catch(() => undefined);
    if (!session.aborted) get().clearAuth();
  },
}));

export const prismClient: PrismClient = new PrismClient({
  baseUrl: initial.serverUrl,
  getAccessToken: () => useAuthStore.getState().accessToken,
  onUnauthorized: async (): Promise<string | null> => {
    const session = prismClient.sessionSignal;
    const refused = useAuthStore.getState();
    return refreshTurn(loginKey(refused) ?? "", session, () => refreshSession(session, refused.accessToken))
      .catch(() => null);
  },
});

async function refreshSession(session: AbortSignal, refused: string | null): Promise<string | null> {
  followSavedSession();
  if (session.aborted) return null;
  const { refreshToken, accessToken, clearAuth } = useAuthStore.getState();
  if (!refreshToken) {
    if (accessToken) clearAuth();
    return null;
  }
  // Another tab refreshed while this one waited its turn.
  if (accessToken && accessToken !== refused && !tokenExpired(accessToken)) return accessToken;
  try {
    const refreshed = await prismClient.refresh(refreshToken);
    if (session.aborted) return null;
    saveSession(credentials(refreshed, undefined, useAuthStore.getState().relay));
    return refreshed.access_token;
  } catch (error) {
    if (!session.aborted && error instanceof PrismApiError && error.code !== "relay_auth_failed" &&
        (error.status === 401 || error.status === 403)) {
      clearAuth();
    }
    return null;
  }
}

/** Names a login across its refreshes. */
export function loginKey({ loginId, user }: Pick<PersistedSession, "loginId" | "user">): string | null {
  // Existing saved logins predate the per-login identifier.
  return user ? loginId ?? user.id : null;
}

/**
 * Takes over what another tab saved. Tabs share one login, and the worker signs the device out
 * when a refresh token is used twice. After a sign-out or a new sign-in elsewhere, this tab
 * becomes what a reload would make it.
 */
export function followSavedSession(): void {
  const saved = unsaved ? null : readSaved();
  const current = useAuthStore.getState();
  if (!saved || (saved.refreshToken === current.refreshToken && saved.serverUrl === current.serverUrl)) return;
  const replaced = loginKey(saved) !== loginKey(current) || saved.serverUrl !== current.serverUrl;
  if (replaced) {
    prismClient.setBaseUrl(saved.serverUrl);
    prismClient.resetSession();
    connectRelay(saved);
  }
  useAuthStore.setState({ relay: undefined, loginId: undefined, ...saved });
}

if (initial.accessToken) connectRelay(initial);
