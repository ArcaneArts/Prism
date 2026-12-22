import { create } from "zustand";
import { PrismApiError, PrismClient, type AuthResponse, type UserDto } from "@prism/api-client";
import type { PlatformAdapter } from "@prism/player";

declare global {
  interface Window {
    __PRISM_PLATFORM__?: PlatformAdapter;
    __PRISM_DEFAULT_API_URL__?: string;
  }
}

const STORAGE_KEY = "prism_session_v1";

interface PersistedSession {
  serverUrl: string;
  accessToken: string | null;
  refreshToken: string | null;
  workerId: string | null;
  user: UserDto | null;
}

function loadPersisted(): PersistedSession {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) return JSON.parse(raw) as PersistedSession;
  } catch {
    // ignore
  }
  const defaultUrl =
    window.__PRISM_DEFAULT_API_URL__ ??
    (window.location.protocol.startsWith("http") ? window.location.origin : "http://127.0.0.1:8420");
  return signedOut(defaultUrl, null);
}

function signedOut(serverUrl: string, workerId: string | null): PersistedSession {
  return { serverUrl, workerId, accessToken: null, refreshToken: null, user: null };
}

function saveSession(session: PersistedSession): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(session));
  } catch {
    // ignore
  }
  useAuthStore.setState(session);
}

function saveCredentials(auth: AuthResponse, workerId?: string): void {
  const current = useAuthStore.getState();
  saveSession({
    serverUrl: current.serverUrl,
    accessToken: auth.access_token,
    refreshToken: auth.refresh_token,
    workerId: workerId ?? current.workerId,
    user: auth.user,
  });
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
    if (link && (!workerId || link.worker_id === workerId)) {
      prismClient.setRelayConfig(link.relay_url, link.key_id, link.linkage_key);
    }
    saveCredentials(auth, workerId);
  },
  setUser: (user) => {
    if (get().user?.id !== user.id) return;
    const { serverUrl, accessToken, refreshToken, workerId } = get();
    saveSession({ serverUrl, accessToken, refreshToken, workerId, user });
  },
  clearAuth: () => {
    prismClient.resetSession();
    clearPrivateData();
    saveSession(signedOut(get().serverUrl, get().workerId));
  },
  signOut: async () => {
    const session = prismClient.sessionSignal;
    await prismClient.logout().catch(() => undefined);
    if (!session.aborted) get().clearAuth();
  },
}));

export const prismClient: PrismClient = new PrismClient({
  baseUrl: initial.serverUrl,
  getAccessToken: () => useAuthStore.getState().accessToken,
  onUnauthorized: async (): Promise<string | null> => {
    const session = prismClient.sessionSignal;
    const { refreshToken, accessToken, clearAuth } = useAuthStore.getState();
    if (!refreshToken) {
      if (accessToken) clearAuth();
      return null;
    }
    try {
      const refreshed = await prismClient.refresh(refreshToken);
      if (session.aborted) return null;
      saveCredentials(refreshed);
      return refreshed.access_token;
    } catch (error) {
      if (!session.aborted && error instanceof PrismApiError && error.code !== "relay_auth_failed" &&
          (error.status === 401 || error.status === 403)) {
        clearAuth();
      }
      return null;
    }
  },
});
