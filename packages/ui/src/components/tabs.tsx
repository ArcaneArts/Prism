import * as React from "react";
import { cn } from "../lib/utils";

export interface TabItem {
  id: string;
  label: React.ReactNode;
  icon?: React.ComponentType<{ className?: string }>;
  /** Small count bubble (hidden when 0/undefined). */
  badge?: number;
  testid?: string;
}

export function CountBadge({ n, className }: { n?: number; className?: string }) {
  if (!n) return null;
  return (
    <span className={cn("min-w-4 rounded-full bg-tint-500/25 px-1 text-center text-[10px] leading-4 text-tint-200 tabular-nums", className)}>
      {n}
    </span>
  );
}

/**
 * Horizontal tabs with a pill that slides to the active tab. Buttons carry `aria-current` so
 * they work as page navigation, not a tablist that owns panels.
 */
export function Tabs({
  items,
  value,
  onChange,
  className,
  "aria-label": ariaLabel,
}: {
  items: TabItem[];
  value: string;
  onChange: (id: string) => void;
  className?: string;
  "aria-label"?: string;
}) {
  const listRef = React.useRef<HTMLDivElement>(null);
  const [pill, setPill] = React.useState<{ left: number; width: number } | null>(null);

  React.useLayoutEffect(() => {
    const list = listRef.current;
    const el = Array.from(list?.querySelectorAll<HTMLElement>("[data-tab]") ?? []).find((t) => t.dataset.tab === value);
    if (!list || !el) {
      setPill(null);
      return;
    }
    const measure = () => setPill({ left: el.offsetLeft, width: el.offsetWidth });
    measure();
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : null;
    ro?.observe(list);
    return () => ro?.disconnect();
  }, [value, items.length]);

  return (
    <nav ref={listRef} className={cn("relative flex items-center gap-0.5 overflow-x-auto", className)} aria-label={ariaLabel}>
      {pill && (
        <span
          aria-hidden
          className="absolute inset-y-0 rounded-md bg-zinc-800 transition-[left,width] duration-300 ease-out"
          style={{ left: pill.left, width: pill.width }}
        />
      )}
      {items.map((t) => {
        const Icon = t.icon;
        const on = t.id === value;
        return (
          <button
            key={t.id}
            type="button"
            data-tab={t.id}
            onClick={() => onChange(t.id)}
            className={cn(
              "relative z-10 flex shrink-0 items-center gap-1.5 rounded-md px-3 py-1.5 text-sm transition-colors",
              on ? "text-foreground" : "text-muted-foreground hover:text-foreground",
            )}
            aria-current={on ? "page" : undefined}
            data-testid={t.testid}
          >
            {Icon && <Icon className={cn("h-4 w-4 transition-colors", on && "text-primary")} />}
            {t.label}
            <CountBadge n={t.badge} />
          </button>
        );
      })}
    </nav>
  );
}
