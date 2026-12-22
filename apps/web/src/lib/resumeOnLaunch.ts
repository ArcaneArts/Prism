import { useEffect, useRef, useSyncExternalStore } from "react";
import { audioSnapshot, restoreAudio, takeLegacyAudioSnapshot, useAudioStore, type AudioSnapshot } from "./audioStore";
import { useDetailStore } from "./detailStore";
import {
  fitLaunchState,
  loadLocalLaunch,
  pagesToKeep,
  readLaunchState,
  RESUME_BACK_MS,
  saveLocalLaunch,
  type LaunchOpen,
  type LaunchState,
} from "./launchState";
import type { Mode } from "./navigation";
import { onProgressSaved } from "./progressSync";
import { prismClient } from "./store";

/** What the app has in front: a video (not a watch party's) or a book. */
export type FrontView =
  | { kind: "video"; itemId: string; title: string; startPositionMs: number }
  | { kind: "book"; itemId: string; title: string }
  | null;

/** Saved here at most once a second, on the worker at most every 15 s (and as the page goes). */
const LOCAL_EVERY_MS = 1_000;
const WORKER_EVERY_MS = 15_000;

/** "Open where I left off" (Settings > General), per device; on unless turned off. */
const PREF_KEY = "prism_resume_on_launch";
const prefListeners = new Set<() => void>();
let resumeOn = (() => {
  try {
    return localStorage.getItem(PREF_KEY) !== "off";
  } catch {
    return true;
  }
})();

export function setResumeOnLaunch(on: boolean): void {
  resumeOn = on;
  try {
    if (on) localStorage.removeItem(PREF_KEY);
    else localStorage.setItem(PREF_KEY, "off");
  } catch {
    // Storage blocked: the choice holds for this session.
  }
  for (const fn of prefListeners) fn();
}

export function useResumeOnLaunchPref(): boolean {
  return useSyncExternalStore(
    (fn) => {
      prefListeners.add(fn);
      return () => prefListeners.delete(fn);
    },
    () => resumeOn,
  );
}

/** Stops saving until the next profile's state is back; set by a profile switch. */
let held = false;
/** Saves the current owner's state now, here and on the worker (set while one is live). */
let flushNow: (() => void) | null = null;
/** The older version's audio spot, read (and removed) once; kept until a launch has used it. */
let legacy: AudioSnapshot | null | undefined;
const legacyAudio = () => (legacy === undefined ? (legacy = takeLegacyAudioSnapshot()) : legacy);

/**
 * Before a profile switch: saves where this profile was and stops saving, so clearing the app for
 * the next one isn't recorded as this one's state. Returns the undo for a switch that failed.
 */
export function holdLaunchState(): () => void {
  flushNow?.();
  held = true;
  return () => {
    held = false;
  };
}

interface Options {
  /** `launchOwner(...)` once the session's profile is known; `null` before (and signed out). */
  owner: string | null;
  device: { id: string; platform: string };
  mode: Mode;
  section: string;
  front: FrontView;
  /**
   * Puts mode, section and the video or book back (`null`: a profile or account with nothing
   * saved, so the app starts clean). Pages and the audio bar are restored here.
   */
  restoreView: (state: LaunchState | null) => void;
}

/**
 * Restores the owner's last state when it's known (unless "Open where I left off" is off on this
 * device), then keeps saving it as the app changes.
 */
export function useResumeOnLaunch({ owner, device, mode, section, front, restoreView }: Options) {
  const view = useRef({ mode, section, front });
  view.current = { mode, section, front };
  const restoreRef = useRef(restoreView);
  restoreRef.current = restoreView;
  /** Set while an owner's state is being saved: queues a save after a change. */
  const changed = useRef<(() => void) | null>(null);
  /** Whether a state was restored in this page yet (the first is the launch). */
  const launched = useRef(false);

  useEffect(() => {
    if (!owner) return;
    const scope = prismClient.profileSignal;
    const firstLaunch = !launched.current;
    held = true;
    let live = true;
    let capturing = false;
    let localTimer = 0;
    let workerTimer = 0;
    let lastSent = "";
    // The open video's last saved spot, and whether it moved since the save before (playing).
    let video: { itemId: string; positionMs: number; playing: boolean } | null = null;

    const build = (): LaunchState => {
      const { mode, section, front } = view.current;
      let open: LaunchOpen | null = null;
      if (front?.kind === "video") {
        const spot =
          video?.itemId === front.itemId ? video : { positionMs: front.startPositionMs, playing: false };
        open = { kind: "video", itemId: front.itemId, title: front.title, ...spot };
      } else if (front) {
        open = front;
      }
      return fitLaunchState({
        v: 1,
        mode,
        section,
        pages: pagesToKeep(useDetailStore.getState().stack),
        open,
        audio: audioSnapshot(),
        savedAt: new Date().toISOString(),
      });
    };
    const saveLocal = (): LaunchState | null => {
      window.clearTimeout(localTimer);
      localTimer = 0;
      if (!capturing || held || scope.aborted) return null;
      const state = build();
      saveLocalLaunch(owner, state);
      return state;
    };
    const saveWorker = (keepalive: boolean) => {
      window.clearTimeout(workerTimer);
      workerTimer = 0;
      const state = saveLocal();
      if (!state) return;
      const { savedAt, ...rest } = state;
      const key = JSON.stringify(rest);
      if (key === lastSent) return;
      lastSent = key;
      prismClient
        .putLaunchState(
          { device_id: device.id, platform: device.platform, state, client_updated_at: savedAt },
          { keepalive },
        )
        .catch(() => {
          lastSent = "";
        });
    };
    const schedule = () => {
      if (!capturing || held || scope.aborted) return;
      if (!localTimer) localTimer = window.setTimeout(saveLocal, LOCAL_EVERY_MS);
      if (!workerTimer) workerTimer = window.setTimeout(() => saveWorker(false), WORKER_EVERY_MS);
    };

    const stopVideo = onProgressSaved((itemId, positionMs) => {
      const front = view.current.front;
      if (front?.kind !== "video" || front.itemId !== itemId) return;
      const before = video?.itemId === itemId ? video.positionMs : front.startPositionMs;
      // A paused player saves the same spot each time; any movement means it was playing.
      video = { itemId, positionMs, playing: positionMs !== before };
      // Right away: the player's last save as the page goes lands after this hook's own.
      saveLocal();
      schedule();
    });
    const stopAudio = useAudioStore.subscribe(schedule);
    const stopPages = useDetailStore.subscribe((s, prev) => {
      if (s.stack !== prev.stack) schedule();
    });
    const onHide = () => {
      if (document.visibilityState === "hidden") saveWorker(true);
    };
    const onPageHide = () => saveWorker(true);
    document.addEventListener("visibilitychange", onHide);
    window.addEventListener("pagehide", onPageHide);
    changed.current = schedule;
    flushNow = () => saveWorker(false);

    const begin = () => {
      if (!live || scope.aborted) return;
      held = false;
      capturing = true;
    };
    /** `touched`: the app was used while the worker's copy loaded, so it stays as it is. */
    const apply = (state: LaunchState | null, touched = false) => {
      if (!live || scope.aborted) return;
      launched.current = true;
      const older = firstLaunch ? legacyAudio() : null;
      legacy = null;
      if (touched) {
        // Already somewhere else: nothing to put back.
      } else if (state) {
        useDetailStore.setState({ stack: state.pages, rootScrollY: 0 });
        restoreAudio(state.audio, state.audio?.playing === false ? 0 : RESUME_BACK_MS);
        restoreRef.current(state);
      } else if (older) {
        restoreAudio(older, RESUME_BACK_MS);
      } else if (!firstLaunch) {
        useDetailStore.setState({ stack: [], rootScrollY: 0 });
        restoreAudio(null);
        restoreRef.current(null);
      }
      // Let the restored view render before it's saved again.
      window.setTimeout(begin, 0);
    };

    const local = loadLocalLaunch(owner);
    if (!resumeOn) {
      // Turned off here: start where the app starts, but keep saving for when it's back on.
      apply(null, true);
    } else if (local) {
      apply(local);
    } else {
      // Nothing here (a fresh install, a cleared browser): the worker's copy, unless the app was
      // used while it loaded.
      const where = () => JSON.stringify([pagesToKeep(useDetailStore.getState().stack), view.current]);
      const before = where();
      prismClient
        .getLaunchState(device.id, device.platform)
        .then((dto) => apply(dto ? readLaunchState(dto.state) : null, where() !== before))
        .catch(() => apply(null, where() !== before));
    }

    return () => {
      live = false;
      capturing = false;
      window.clearTimeout(localTimer);
      window.clearTimeout(workerTimer);
      stopVideo();
      stopAudio();
      stopPages();
      document.removeEventListener("visibilitychange", onHide);
      window.removeEventListener("pagehide", onPageHide);
      changed.current = null;
      flushNow = null;
    };
  }, [owner, device.id, device.platform]);

  const frontKey = front ? `${front.kind}:${front.itemId}` : "";
  useEffect(() => {
    changed.current?.();
  }, [mode, section, frontKey]);
}
