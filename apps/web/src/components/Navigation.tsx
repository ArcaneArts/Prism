import { ChevronDown } from "lucide-react";
import { BarBlur, CountBadge, Menu, MenuItem, Tabs, cn, useContentBelow } from "@prism/ui";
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
  const Icon = current.icon;
  return (
    <Menu
      width={208}
      trigger={(props, open) => (
        <button
          type="button"
          {...props}
          className="flex items-center gap-2 rounded-lg px-2 py-1.5 text-lg font-semibold tracking-tight hover:bg-zinc-900"
          data-testid="mode-switch"
          data-mode={current.id}
        >
          <Icon className="h-5 w-5 text-tint-400" />
          {current.label}
          <ChevronDown className={cn("h-4 w-4 text-muted-foreground transition-transform", open && "rotate-180")} />
        </button>
      )}
    >
      {modes.map((m) => (
        <MenuItem
          key={m.id}
          icon={m.icon}
          iconColor={m.accent.color}
          selected={m.id === current.id}
          onSelect={() => onSelect(m.id)}
          data-testid={`nav-${m.id}`}
        >
          {m.label}
        </MenuItem>
      ))}
    </Menu>
  );
}

interface SectionNavProps {
  mode: ModeDef;
  active: string;
  onSelect: (section: string) => void;
  badges?: Record<string, number | undefined>;
}

/** Wide screens: the current mode's sections inline in the header. */
export function SectionTabs({ mode, active, onSelect, badges }: SectionNavProps) {
  return (
    <Tabs
      aria-label={`${mode.label} sections`}
      value={active}
      onChange={onSelect}
      items={mode.sections.map((s) => ({
        id: s.id,
        label: s.label,
        icon: s.icon,
        badge: badges?.[s.id],
        testid: `${mode.id}-sub-${s.id}`,
      }))}
    />
  );
}

/**
 * Phones: the current mode's sections as a bottom tab bar. Its material is a {@link BarBlur} that
 * tapers above the bar while content is under it. `taper={false}` makes it a full blur with no
 * taper, for when another bar (the mini player) sits directly on top and carries the taper instead.
 */
export function BottomTabBar({ mode, active, onSelect, badges, taper = true }: SectionNavProps & { taper?: boolean }) {
  const contentBelow = useContentBelow();
  return (
    <nav
      className="fixed inset-x-0 bottom-0 z-40 pb-[env(safe-area-inset-bottom)]"
      aria-label={`${mode.label} sections`}
      data-testid="bottom-tab-bar"
    >
      <BarBlur edge="top" taper={taper} overhang={contentBelow} />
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
                "relative flex flex-col items-center justify-center gap-0.5 text-[10px] font-medium transition-colors",
                on ? "text-tint-300" : "text-muted-foreground",
              )}
              aria-current={on ? "page" : undefined}
              data-testid={`${mode.id}-sub-${s.id}`}
            >
              <span
                aria-hidden
                className={cn(
                  "absolute top-0 h-0.5 w-8 rounded-full bg-primary transition-all duration-300",
                  on ? "opacity-100" : "scale-x-0 opacity-0",
                )}
              />
              <span className="relative">
                <Icon className={cn("h-5 w-5 transition-transform duration-300", on && "-translate-y-0.5")} />
                {badges?.[s.id] ? (
                  <span className="absolute -right-2.5 -top-1.5">
                    <CountBadge n={badges[s.id]} />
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
