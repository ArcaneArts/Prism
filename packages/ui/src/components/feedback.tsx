import * as React from "react";
import { cn } from "../lib/utils";

export function Skeleton({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("prism-shimmer rounded-md bg-zinc-800/60", className)} aria-hidden {...props} />;
}

/** Thin progress bar in the accent color. `value` is 0..1. */
export function ProgressBar({ value, className, ...props }: { value: number } & React.HTMLAttributes<HTMLDivElement>) {
  const pct = Math.max(0, Math.min(100, value * 100));
  return (
    <div className={cn("h-1 overflow-hidden rounded-full bg-zinc-800", className)} role="progressbar" aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100} {...props}>
      <div className="h-full rounded-full bg-primary transition-[width] duration-500" style={{ width: `${pct}%` }} />
    </div>
  );
}

export function EmptyState({
  icon: Icon,
  title,
  children,
  action,
  className,
  testid,
}: {
  icon: React.ComponentType<{ className?: string }>;
  title: string;
  children?: React.ReactNode;
  action?: React.ReactNode;
  className?: string;
  testid?: string;
}) {
  return (
    <div className={cn("flex flex-col items-center gap-3 rounded-2xl border border-dashed border-border px-6 py-14 text-center", className)} data-testid={testid}>
      <div className="rounded-2xl bg-tint-500/10 p-4 text-tint-300 ring-1 ring-tint-500/20">
        <Icon className="h-8 w-8" />
      </div>
      <h3 className="text-base font-semibold">{title}</h3>
      {children && <div className="max-w-sm text-sm text-muted-foreground">{children}</div>}
      {action}
    </div>
  );
}
