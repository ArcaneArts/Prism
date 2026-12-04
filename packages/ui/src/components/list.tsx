import * as React from "react";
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

/** Rounded group of rows separated by hairlines. */
export function List({ title, action, className, children, ...props }: React.HTMLAttributes<HTMLDivElement> & { title?: React.ReactNode; action?: React.ReactNode }) {
  return (
    <section className="space-y-2">
      {(title || action) && (
        <div className="flex items-center justify-between gap-3 px-1">
          {title && <h2 className="text-xs font-medium uppercase tracking-wide text-muted-foreground">{title}</h2>}
          {action}
        </div>
      )}
      <div className={cn("divide-y divide-border overflow-hidden rounded-xl border border-border bg-card", className)} {...props}>
        {children}
      </div>
    </section>
  );
}

export interface ListRowProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "title"> {
  leading?: React.ReactNode;
  title: React.ReactNode;
  detail?: React.ReactNode;
  /** Buttons/badges on the right. */
  trailing?: React.ReactNode;
  active?: boolean;
}

export function ListRow({ leading, title, detail, trailing, active, className, onClick, ...props }: ListRowProps) {
  return (
    <div
      className={cn(
        "flex items-center gap-3 px-4 py-3 transition-colors",
        onClick && "cursor-pointer hover:bg-zinc-900/70",
        active && "bg-tint-950/40",
        className,
      )}
      onClick={onClick}
      {...props}
    >
      {leading && <div className="shrink-0 text-muted-foreground">{leading}</div>}
      <div className="min-w-0 flex-1">
        <div className={cn("flex flex-wrap items-center gap-2 text-sm font-medium", active && "text-tint-200")}>{title}</div>
        {detail && <div className="truncate text-xs text-muted-foreground">{detail}</div>}
      </div>
      {trailing && <div className="flex shrink-0 items-center gap-1.5" onClick={(e) => e.stopPropagation()}>{trailing}</div>}
    </div>
  );
}

/** Row of filters/actions above content; collapses when empty. */
export function Toolbar({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("flex flex-wrap items-center gap-2 empty:hidden", className)} {...props} />;
}
