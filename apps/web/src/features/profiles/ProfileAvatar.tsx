import { useState } from "react";
import type { ProfileDto } from "@prism/api-client";
import { Baby } from "lucide-react";
import { ArtworkImage, cn } from "@prism/ui";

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
  xl: "size-20 text-2xl",
} as const;

/**
 * A round avatar: the picture (`src`) when there is one, else initials (a kids profile shows a
 * baby) on `color`, or on a hue fixed per name.
 */
export function ProfileAvatar({
  name,
  kids = false,
  src,
  color,
  size = "md",
  className,
}: {
  name: string;
  kids?: boolean;
  src?: string | null;
  color?: string | null;
  size?: keyof typeof SIZES;
  className?: string;
}) {
  const [failed, setFailed] = useState<string | null>(null);
  const base = cn("grid shrink-0 place-items-center overflow-hidden rounded-full font-semibold leading-none", SIZES[size], className);
  if (src && failed !== src) {
    return <ArtworkImage src={src} alt="" aria-hidden onError={() => setFailed(src)} className={cn(base, "object-cover")} />;
  }
  const hue = hueFor(name);
  const style = color
    ? { background: `color-mix(in oklab, ${color} 55%, var(--color-background))`, color: `color-mix(in oklab, ${color} 25%, var(--tint-ink))` }
    : { background: `light-dark(hsl(${hue} 55% 86%), hsl(${hue} 38% 26%))`, color: `light-dark(hsl(${hue} 45% 28%), hsl(${hue} 85% 86%))` };
  return (
    <span aria-hidden className={base} style={style}>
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
