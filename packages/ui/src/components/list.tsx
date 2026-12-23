import * as React from "react";
import { Progressive } from "../lib/hooks";
import { cn } from "../lib/utils";

/** Section title with an optional trailing action (e.g. "Play all"). */
export function SectionHeader({
  title,
  action,
  className,
  as: Tag = "h2",
}: {
  title: React.ReactNode;
  action?: React.ReactNode;
  className?: string;
  as?: "h2" | "h3";
}) {
  return (
    <div className={cn("flex items-center justify-between gap-3", className)}>
      <Tag className="text-lg font-semibold tracking-tight">{title}</Tag>
      {action}
    </div>
  );
}

/**
 * A flat list of rows: no card, no border, no dividers. Rows are separated by their own padding
 * and a small gap, like Material list tiles. The rows bleed 0.75rem past the content edge so their
 * text lines up with the rest of the page while the hover/active highlight gets some room.
 */
export function List({ title, action, className, children, ...props }: React.HTMLAttributes<HTMLDivElement> & { title?: React.ReactNode; action?: React.ReactNode }) {
  return (
    <section className="space-y-1">
      {(title || action) && (
        <div className="flex min-h-8 items-center justify-between gap-3">
          {title && <h2 className="text-xs font-medium uppercase tracking-wide text-muted-foreground">{title}</h2>}
          {action}
        </div>
      )}
      <div className={cn("-mx-3 flex flex-col gap-0.5", className)} {...props}>
        <Progressive first={24}>{children}</Progressive>
      </div>
    </section>
  );
}

export interface ListRowProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "title"> {
  /** Icon shown in a round, accent-tinted avatar at the start of the row. */
  icon?: React.ComponentType<{ className?: string }>;
  /** Any other leading content (artwork, a play button), shown as is. Ignored when `icon` is set. */
  leading?: React.ReactNode;
  title: React.ReactNode;
  detail?: React.ReactNode;
  /** Buttons/badges on the right. On narrow rows they wrap below the text, still right-aligned. */
  trailing?: React.ReactNode;
  active?: boolean;
}

/**
 * One list tile. Flat: no background until hovered (only when it has `onClick`) or `active`.
 * With `onClick` the row is a keyboard-reachable button (Enter/Space).
 */
export function ListRow({ icon: Icon, leading, title, detail, trailing, active, className, onClick, onKeyDown, ...props }: ListRowProps) {
  const interactive = Boolean(onClick);
  return (
    <div
      className={cn(
        "flex min-h-14 flex-wrap items-center gap-x-3 gap-y-2 rounded-lg px-3 py-2 transition-colors",
        interactive && "cursor-pointer hover:bg-wash/[0.04] focus-visible:bg-wash/[0.06] focus-visible:outline-none active:bg-wash/[0.07]",
        active && "bg-tint-950/40 hover:bg-tint-950/50",
        className,
      )}
      onClick={onClick}
      role={interactive ? "button" : undefined}
      tabIndex={interactive ? 0 : undefined}
      onKeyDown={(e) => {
        onKeyDown?.(e);
        if (!interactive || e.defaultPrevented || e.target !== e.currentTarget) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          e.currentTarget.click();
        }
      }}
      {...props}
    >
      <div className="flex min-w-0 flex-[1_1_14rem] items-center gap-3">
        {Icon ? (
          <div className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-950 text-tint-300">
            <Icon className="h-[18px] w-[18px]" />
          </div>
        ) : (
          leading && <div className="shrink-0">{leading}</div>
        )}
        <div className="min-w-0 flex-1">
          <div className={cn("flex min-w-0 flex-wrap items-center gap-2 text-sm font-medium", active && "text-tint-200")}>{title}</div>
          {detail && <div className="truncate text-xs text-muted-foreground">{detail}</div>}
        </div>
      </div>
      {trailing && (
        <div className="ml-auto flex max-w-full shrink-0 flex-wrap items-center justify-end gap-1.5" onClick={(e) => e.stopPropagation()}>
          {trailing}
        </div>
      )}
    </div>
  );
}

/** A round, accent-tinted button the size of a row's avatar, for a row's main action (e.g. play). */
export function ListAvatarButton({
  icon: Icon,
  label,
  className,
  ...props
}: Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "children"> & { icon: React.ComponentType<{ className?: string }>; label: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={cn(
        "grid size-10 shrink-0 place-items-center rounded-full bg-tint-950 text-tint-300 transition-colors hover:bg-[color-mix(in_oklab,var(--accent)_42%,var(--color-background))] hover:text-tint-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
        className,
      )}
      {...props}
    >
      <Icon className="h-4 w-4 fill-current" />
    </button>
  );
}

/** Row of filters/actions above content; collapses when empty. */
export function Toolbar({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("flex flex-wrap items-center gap-2 empty:hidden", className)} {...props} />;
}
