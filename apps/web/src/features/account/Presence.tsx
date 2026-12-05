import type { UserDto } from "@prism/api-client";
import { cn } from "@prism/ui";
import { presenceOf, type PresenceTone } from "./format";

const DOT: Record<PresenceTone, string> = {
  playing: "bg-emerald-400",
  active: "bg-emerald-400",
  idle: "bg-zinc-500",
  off: "bg-amber-400",
};

/** A small dot for a user's presence; it pulses while they're playing something. */
export function PresenceDot({ tone, className }: { tone: PresenceTone; className?: string }) {
  return (
    <span className={cn("relative inline-flex size-2.5 shrink-0", className)} aria-hidden>
      {tone === "playing" && <span className={cn("absolute inset-0 animate-ping rounded-full opacity-60 motion-reduce:hidden", DOT[tone])} />}
      <span className={cn("relative size-2.5 rounded-full", DOT[tone])} />
    </span>
  );
}

/** "● Watching Echo", "● Active now", "Seen 2 days ago". */
export function PresenceLabel({ user, dot = true, className }: { user: UserDto; dot?: boolean; className?: string }) {
  const p = presenceOf(user);
  return (
    <span
      className={cn("inline-flex min-w-0 items-center gap-1.5", p.tone === "playing" && "text-foreground", className)}
      data-testid={`presence-${user.username}`}
      data-tone={p.tone}
    >
      {dot && p.tone !== "idle" && <PresenceDot tone={p.tone} />}
      <span className="truncate">{p.label}</span>
    </span>
  );
}
