import type { UserDto } from "@prism/api-client";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** "just now", "5 min ago", "3 h ago", "2 days ago", else the date. */
export function ago(iso: string, now = Date.now()): string {
  const d = now - new Date(iso).getTime();
  if (d < MINUTE) return "just now";
  if (d < HOUR) return `${Math.floor(d / MINUTE)} min ago`;
  if (d < DAY) return `${Math.floor(d / HOUR)} h ago`;
  if (d < 7 * DAY) {
    const days = Math.floor(d / DAY);
    return days === 1 ? "yesterday" : `${days} days ago`;
  }
  return new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

/** "0.5 s", "40 s", "45 min", "12 h", "3.5 h". */
export function duration(ms: number): string {
  if (ms > 0 && ms < 10_000) return `${Math.max(0.1, Math.round(ms / 100) / 10)} s`;
  if (ms > 0 && ms < MINUTE) return `${Math.round(ms / 1000)} s`;
  if (ms < HOUR) return `${Math.round(ms / MINUTE)} min`;
  const h = ms / HOUR;
  return `${h < 10 ? Math.round(h * 10) / 10 : Math.round(h)} h`;
}

const VIDEO = new Set(["movie", "episode", "extra", "unclassified_video"]);
const AUDIO = new Set(["track", "audiobook", "podcast_episode", "unclassified_audio", "album"]);

/** "Watching", "Listening to" or "Reading", by what the title is. */
export function verbFor(kind: string, past = false): string {
  if (VIDEO.has(kind)) return past ? "Watched" : "Watching";
  if (AUDIO.has(kind)) return past ? "Listened to" : "Listening to";
  return past ? "Read" : "Reading";
}

/** Seen this recently counts as active now. */
const ACTIVE_WINDOW = 5 * MINUTE;

export type PresenceTone = "playing" | "active" | "idle" | "off";

/** What a user is up to: playing something, active now, last seen, never signed in or disabled. */
export function presenceOf(u: UserDto, now = Date.now()): { label: string; tone: PresenceTone } {
  if (u.is_disabled) return { label: "Disabled", tone: "off" };
  if (u.watching) return { label: `${verbFor(u.watching.item_kind)} ${u.watching.title}`, tone: "playing" };
  if (!u.last_seen_at) return { label: "Never signed in", tone: "idle" };
  if (now - new Date(u.last_seen_at).getTime() < ACTIVE_WINDOW) return { label: "Active now", tone: "active" };
  return { label: `Seen ${ago(u.last_seen_at, now)}`, tone: "idle" };
}

export const roleOf = (u: UserDto) => (u.is_owner ? "Owner" : u.is_admin ? "Admin" : "Member");

export const joined = (iso: string) =>
  `Joined ${new Date(iso).toLocaleDateString(undefined, { month: "long", year: "numeric" })}`;

/** "1 play", "3 plays". */
export function count(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}
