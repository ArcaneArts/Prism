import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "@prism/ui";
import type { Mode, ModeDef } from "../lib/navigation";

/** Top-left menu that switches between Watch / Listen / Read / Import / Admin. */
export function ModeSwitcher({
  modes,
  current,
  onSelect,
}: {
  modes: ModeDef[];
  current: ModeDef;
  onSelect: (mode: Mode) => void;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onPointer = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const Icon = current.icon;
  return (
    <div className="relative" ref={ref}>
      <button
        type="button"
        className="flex items-center gap-2 rounded-lg px-2 py-1.5 text-lg font-semibold tracking-tight hover:bg-zinc-900"
        onClick={() => setOpen(!open)}
        aria-haspopup="menu"
        aria-expanded={open}
        data-testid="mode-switch"
        data-mode={current.id}
      >
        <Icon className="h-5 w-5 text-tint-400" />
        {current.label}
        <ChevronDown className={cn("h-4 w-4 text-muted-foreground transition-transform", open && "rotate-180")} />
      </button>
      {open && (
        <div
          role="menu"
          className="absolute left-0 top-full z-50 mt-1 w-52 rounded-xl border border-zinc-800 bg-zinc-950 p-1 shadow-2xl"
        >
          {modes.map((m) => {
            const MIcon = m.icon;
            const active = m.id === current.id;
            return (
              <button
                key={m.id}
                type="button"
                role="menuitem"
                className={cn(
                  "flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left text-sm hover:bg-zinc-900",
                  active && "text-tint-300",
                )}
                onClick={() => {
                  setOpen(false);
                  onSelect(m.id);
                }}
                data-testid={`nav-${m.id}`}
              >
                <MIcon className="h-4 w-4" style={{ color: m.accent.color }} />
                <span className="flex-1">{m.label}</span>
                {active && <Check className="h-4 w-4" />}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

interface SectionNavProps {
  mode: ModeDef;
  active: string;
  onSelect: (section: string) => void;
  badges?: Record<string, number | undefined>;
}

function Count({ n }: { n?: number }) {
  if (!n) return null;
  return (
    <span className="min-w-4 rounded-full bg-tint-500/25 px-1 text-[10px] leading-4 text-tint-200 tabular-nums">{n}</span>
  );
}

/** Wide screens: the current mode's sections inline in the header. */
export function SectionTabs({ mode, active, onSelect, badges }: SectionNavProps) {
  return (
    <nav className="flex items-center gap-0.5 overflow-x-auto" aria-label={`${mode.label} sections`}>
      {mode.sections.map((s) => {
        const Icon = s.icon;
        const on = s.id === active;
        return (
          <button
            key={s.id}
            type="button"
            onClick={() => onSelect(s.id)}
            className={cn(
              "flex shrink-0 items-center gap-1.5 rounded-md px-3 py-1.5 text-sm transition-colors",
              on ? "bg-zinc-800 text-foreground" : "text-muted-foreground hover:bg-zinc-900 hover:text-foreground",
            )}
            aria-current={on ? "page" : undefined}
            data-testid={`${mode.id}-sub-${s.id}`}
          >
            <Icon className={cn("h-4 w-4", on && "text-primary")} />
            {s.label}
            <Count n={badges?.[s.id]} />
          </button>
        );
      })}
    </nav>
  );
}

/** Phones: the current mode's sections as a bottom tab bar. */
export function BottomTabBar({ mode, active, onSelect, badges }: SectionNavProps) {
  return (
    <nav
      className="fixed inset-x-0 bottom-0 z-40 border-t border-zinc-800 bg-zinc-950/95 backdrop-blur-md pb-[env(safe-area-inset-bottom)]"
      aria-label={`${mode.label} sections`}
      data-testid="bottom-tab-bar"
    >
      <div className="grid h-14" style={{ gridTemplateColumns: `repeat(${mode.sections.length}, minmax(0, 1fr))` }}>
        {mode.sections.map((s) => {
          const Icon = s.icon;
          const on = s.id === active;
          return (
            <button
              key={s.id}
              type="button"
              onClick={() => onSelect(s.id)}
              className={cn(
                "flex flex-col items-center justify-center gap-0.5 text-[10px] font-medium",
                on ? "text-tint-300" : "text-muted-foreground",
              )}
              aria-current={on ? "page" : undefined}
              data-testid={`${mode.id}-sub-${s.id}`}
            >
              <span className="relative">
                <Icon className="h-5 w-5" />
                {badges?.[s.id] ? (
                  <span className="absolute -right-2.5 -top-1.5">
                    <Count n={badges[s.id]} />
                  </span>
                ) : null}
              </span>
              <span className="max-w-full truncate px-0.5">{s.label}</span>
            </button>
          );
        })}
      </div>
    </nav>
  );
}
