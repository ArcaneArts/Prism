import { create } from "zustand";
import { PrismClient, type AuthResponse, type UserDto } from "@prism/api-client";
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
  return {
    serverUrl: defaultUrl,
    accessToken: null,
    refreshToken: null,
    workerId: null,
    user: null,
  };
}

function savePersisted(s: PersistedSession): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(s));
  } catch {
    // ignore
  }
}

interface AuthState extends PersistedSession {
  setServerUrl: (url: string) => void;
  setAuth: (auth: AuthResponse, workerId?: string) => void;
  /** The signed-in user changed (their name, picture or color). */
  setUser: (user: UserDto) => void;
  clearAuth: () => void;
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

export const useAuthStore = create<AuthState>((set, get) => ({
  ...initial,
  setServerUrl: (serverUrl) => {
    const clean = serverUrl.replace(/\/+$/, "");
    prismClient.setBaseUrl(clean);
    const next = { ...get(), serverUrl: clean };
    savePersisted({
      serverUrl: next.serverUrl,
      accessToken: next.accessToken,
      refreshToken: next.refreshToken,
      workerId: next.workerId,
      user: next.user,
    });
    set({ serverUrl: clean });
  },
  setAuth: (auth, workerId) => {
    const next: PersistedSession = {
      serverUrl: get().serverUrl,
      accessToken: auth.access_token,
      refreshToken: auth.refresh_token,
      workerId: workerId ?? get().workerId,
      user: auth.user,
    };
    savePersisted(next);
    set(next);
  },
  setUser: (user) => {
    const { serverUrl, accessToken, refreshToken, workerId } = get();
    savePersisted({ serverUrl, accessToken, refreshToken, workerId, user });
    set({ user });
  },
  clearAuth: () => {
    clearLegacyFileKeys();
    // Desktop/Mobile: wipe decrypted offline vault, lock-screen state and secure storage.
    void window.__PRISM_PLATFORM__?.onLogout?.().catch(() => {});
    const next: PersistedSession = {
      serverUrl: get().serverUrl,
      accessToken: null,
      refreshToken: null,
      workerId: get().workerId,
      user: null,
    };
    savePersisted(next);
    set(next);
  },
}));

export const prismClient: PrismClient = new PrismClient({
  baseUrl: initial.serverUrl,
  getAccessToken: () => useAuthStore.getState().accessToken,
  onUnauthorized: async (): Promise<string | null> => {
    const rt = useAuthStore.getState().refreshToken;
    if (!rt) {
      useAuthStore.getState().clearAuth();
      return null;
    }
    try {
      const refreshed: AuthResponse = await prismClient.refresh(rt);
      useAuthStore.getState().setAuth(refreshed);
      return refreshed.access_token;
    } catch {
      useAuthStore.getState().clearAuth();
      return null;
    }
  },
});
