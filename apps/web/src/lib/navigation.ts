import { useCallback, useEffect, useState } from "react";
import { setAccentVars, stopAccentFade } from "./accentFade";
import {
  BookOpen,
  Clapperboard,
  Compass,
  Download,
  Film,
  Headphones,
  Home,
  Import,
  Layers,
  LayoutDashboard,
  Library,
  ListMusic,
  ListOrdered,
  Mic,
  Server,
  Settings,
  Shield,
  SlidersHorizontal,
  Target,
  Tv,
  Users,
  type LucideIcon,
} from "lucide-react";

/** Top-level areas, picked from the mode menu (top left). Each has its own sections. */
export type Mode = "watch" | "listen" | "read" | "settings" | "admin";

/** App-wide accent color; `on` is the text color used on top of it (buttons, badges). */
export interface Accent {
  color: string;
  on: string;
  /** The focus ring, when the accent itself would read as an error there (Watch's red). */
  ring?: string;
}

const PRISM: Accent = { color: "#8b5cf6", on: "#ffffff" };
// Red; a focused field ringed in red reads as an error, so Watch's focus ring is neutral.
const WATCH: Accent = { color: "#e3242b", on: "#ffffff", ring: "color-mix(in oklab, var(--color-foreground) 55%, transparent)" };
const LISTEN: Accent = { color: "#1ed760", on: "#04140b" }; // Spotify green
const READ: Accent = { color: "#3b82f6", on: "#ffffff" }; // blue

export interface SectionDef {
  id: string;
  label: string;
  icon: LucideIcon;
}

export interface ModeDef {
  id: Mode;
  label: string;
  icon: LucideIcon;
  /** Tints the whole mode; sections never override it. */
  accent: Accent;
  sections: SectionDef[];
}

export const MODES: ModeDef[] = [
  {
    id: "watch",
    label: "Watch",
    icon: Film,
    accent: WATCH,
    sections: [
      { id: "home", label: "Home", icon: Home },
      { id: "movies", label: "Movies", icon: Clapperboard },
      { id: "shows", label: "Shows", icon: Tv },
      { id: "collections", label: "Collections", icon: Layers },
      { id: "podcasts", label: "Podcasts", icon: Mic },
    ],
  },
  {
    id: "listen",
    label: "Listen",
    icon: Headphones,
    accent: LISTEN,
    sections: [
      // Browse covers music, podcasts and audiobooks through its category tiles.
      { id: "music", label: "Browse", icon: Compass },
      { id: "playlists", label: "Playlists", icon: ListMusic },
      { id: "queue", label: "Queue", icon: ListOrdered },
    ],
  },
  {
    id: "read",
    label: "Read",
    icon: BookOpen,
    accent: READ,
    sections: [
      { id: "library", label: "Library", icon: Library },
      { id: "progress", label: "Progress", icon: Target },
    ],
  },
  {
    id: "settings",
    label: "Settings",
    icon: Settings,
    accent: PRISM,
    sections: [
      { id: "general", label: "General", icon: SlidersHorizontal },
      { id: "offline", label: "Offline", icon: Download },
      { id: "watch", label: "Watch", icon: Film },
      { id: "listen", label: "Listen", icon: Headphones },
      // Main profile only (App drops it for kids / parental profiles).
      { id: "import", label: "Import", icon: Import },
    ],
  },
  {
    id: "admin",
    label: "Admin",
    icon: Shield,
    accent: PRISM,
    sections: [
      { id: "dashboard", label: "Dashboard", icon: LayoutDashboard },
      { id: "settings", label: "Server", icon: Server },
      { id: "libraries", label: "Libraries", icon: Library },
      { id: "users", label: "Users", icon: Users },
    ],
  },
];

export const modeDef = (mode: Mode): ModeDef => MODES.find((m) => m.id === mode)!;

export function accentFor(mode: Mode): Accent {
  return modeDef(mode).accent;
}

/**
 * Sets the app-wide accent (`--accent`, `--accent-on`, `--accent-ring`) on the root. On a detail
 * page (`prism-detail`) the color crossfades to the artwork's (`setAccentVars`); elsewhere it snaps
 * under the page's blur-in.
 */
export function applyAccent(accent: Accent | null) {
  const root = document.documentElement;
  const style = root.style;
  if (!accent) {
    stopAccentFade(root);
    style.removeProperty("--accent");
    style.removeProperty("--accent-on");
    style.removeProperty("--accent-ring");
    return;
  }
  if (accent.ring) style.setProperty("--accent-ring", accent.ring);
  else style.removeProperty("--accent-ring");
  setAccentVars(root, accent, root.classList.contains("prism-detail"));
}

/** Where `prism:navigate` (the desktop tray) and older tab names land. */
const LEGACY_TARGETS: Record<string, [Mode, string?]> = {
  watch: ["watch"],
  listen: ["listen"],
  read: ["read"],
  settings: ["settings", "general"],
  pending: ["settings", "import"],
  import: ["settings", "import"],
  admin: ["admin", "settings"],
};

/** A `prism:navigate` target: a legacy name, or `mode/section` (e.g. `listen/playlists`). */
export function resolveTarget(name: string): [Mode, string?] | null {
  const legacy = LEGACY_TARGETS[name];
  if (legacy) return legacy;
  const [mode, section] = name.split("/");
  const def = MODES.find((m) => m.id === mode);
  if (!def || !section || !def.sections.some((s) => s.id === section)) return null;
  return [def.id, section];
}

/** Opens a mode's section from anywhere (App listens for `prism:navigate`). */
export function navigateTo(mode: Mode, section: string) {
  window.dispatchEvent(new CustomEvent("prism:navigate", { detail: `${mode}/${section}` }));
}

interface NavState {
  mode: Mode;
  /** The last section opened in each mode, so switching back returns there. */
  sections: Record<Mode, string>;
}

const STORAGE_KEY = "prism_nav_v1";

function defaults(): NavState {
  return {
    mode: "watch",
    sections: Object.fromEntries(MODES.map((m) => [m.id, m.sections[0]!.id])) as Record<Mode, string>,
  };
}

function load(): NavState {
  const base = defaults();
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return base;
    const saved = JSON.parse(raw) as Partial<NavState>;
    const mode = MODES.some((m) => m.id === saved.mode) ? (saved.mode as Mode) : base.mode;
    const sections = { ...base.sections };
    for (const m of MODES) {
      const s = saved.sections?.[m.id];
      if (s && m.sections.some((d) => d.id === s)) sections[m.id] = s;
    }
    return { mode, sections };
  } catch {
    return base;
  }
}

/** Current mode + section, remembered across reloads (per browser / device). */
export function useNavigation(allowed: Mode[]) {
  const [state, setState] = useState<NavState>(load);

  useEffect(() => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
    } catch {
      // storage unavailable (private mode); navigation still works for this session
    }
  }, [state]);

  const mode = allowed.includes(state.mode) ? state.mode : "watch";
  const section = state.sections[mode];

  const go = useCallback((next: Mode, nextSection?: string) => {
    setState((s) => ({
      mode: next,
      sections: nextSection ? { ...s.sections, [next]: nextSection } : s.sections,
    }));
  }, []);

  return { mode, section, go };
}

/** Tracks a CSS media query. */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const mql = window.matchMedia(query);
    const onChange = () => setMatches(mql.matches);
    onChange();
    mql.addEventListener("change", onChange);
    return () => mql.removeEventListener("change", onChange);
  }, [query]);
  return matches;
}
