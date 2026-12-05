import type { ProfileDto } from "@prism/api-client";
import { Baby } from "lucide-react";
import { cn } from "@prism/ui";

/** Up to two initials: "Dan Miller" → "DM", "kiddo" → "K". */
function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const letters = words.length > 1 ? [words[0]!, words[words.length - 1]!] : words.slice(0, 1);
  return letters.map((w) => Array.from(w)[0]!.toUpperCase()).join("") || "?";
}

/** A hue that stays the same for a name, so each profile keeps its color everywhere. */
function hueFor(name: string): number {
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.codePointAt(0)!) % 360;
  return h;
}

const SIZES = {
  sm: "size-6 text-[10px]",
  md: "size-8 text-xs",
  lg: "size-10 text-sm",
} as const;

/** A round avatar with a profile's initials (a kids profile shows a baby). */
export function ProfileAvatar({
  name,
  kids = false,
  size = "md",
  className,
}: {
  name: string;
  kids?: boolean;
  size?: keyof typeof SIZES;
  className?: string;
}) {
  const hue = hueFor(name);
  return (
    <span
      aria-hidden
      className={cn("grid shrink-0 place-items-center rounded-full font-semibold leading-none", SIZES[size], className)}
      style={{ background: `hsl(${hue} 38% 26%)`, color: `hsl(${hue} 85% 86%)` }}
    >
      {kids ? <Baby className="size-[55%]" /> : initials(name)}
    </span>
  );
}

/** What a profile is, in a few words: "Kids", "Up to PG-13", or `fallback`. */
export function profileKind(profile: ProfileDto | null, fallback: string): string {
  if (!profile) return fallback;
  if (profile.is_kids) return "Kids profile";
  if (profile.max_content_rating) return `Up to ${profile.max_content_rating}`;
  return "Profile";
}
