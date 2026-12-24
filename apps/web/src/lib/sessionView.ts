import { QueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { useAudioStore } from "./audioStore";
import { useDetailStore } from "./detailStore";
import { publishMediaSession } from "./mediaSession";
import { SESSION_KEY, followSavedSession, loginKey, prismClient, useAuthStore } from "./store";

const newView = (generation: number) => ({
  generation,
  session: prismClient.sessionSignal,
  queries: new QueryClient(),
});

export const useSessionView = create(() => newView(0));

function resetView() {
  const previous = useSessionView.getState();
  previous.queries.clear();
  useAudioStore.setState(useAudioStore.getInitialState(), true);
  useDetailStore.setState(useDetailStore.getInitialState(), true);
  publishMediaSession(null);
  useSessionView.setState(newView(previous.generation + 1));
}

useAuthStore.subscribe(() => {
  if (useSessionView.getState().session.aborted) resetView();
});

// The worker switches the whole session family. Other tabs can have an
// offline player or a delayed room welcome even after authorization changes.
const PROFILE_SWITCH = "prism_profile_switch_v1";

export function notifyProfileSwitch() {
  const key = loginKey(useAuthStore.getState());
  if (!key) return;
  try {
    localStorage.setItem(PROFILE_SWITCH, key);
    localStorage.removeItem(PROFILE_SWITCH);
  } catch {
    // With storage disabled the login itself is confined to this tab.
  }
}

/** Keeps this tab on the login and profile that another tab of this browser changed. */
export function listenToOtherTabs() {
  const receive = (event: StorageEvent) => {
    if (event.key === SESSION_KEY) return followSavedSession();
    if (event.key !== PROFILE_SWITCH || !event.newValue || event.newValue !== loginKey(useAuthStore.getState())) return;
    // Read the new restrictions from the worker. The event carries no permissions.
    prismClient.invalidateProfile();
    resetView();
  };
  window.addEventListener("storage", receive);
  return () => window.removeEventListener("storage", receive);
}
