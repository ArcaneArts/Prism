import { ChevronDown } from "lucide-react";
import { BarBlur, CountBadge, Menu, MenuItem, cn, useContentBelow } from "@prism/ui";
import type { Mode, ModeDef } from "../lib/navigation";

/** Top-left menu that switches between Watch / Listen / Read / Settings / Admin. */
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

export function DesktopSidebar({ modes, mode, active, onMode, onSelect, badges }: SectionNavProps & {
  modes: ModeDef[];
  onMode: (mode: ModeDef) => void;
}) {
  return (
    <nav aria-label="Library navigation" data-testid="desktop-sidebar" data-mode={mode.id}
      className="desktop-sidebar min-h-0 flex-1 overflow-y-auto px-3 pt-[calc(var(--app-inset-top)+0.75rem)] pb-2">
      {modes.map((entry) => (
        <div key={entry.id} className="mb-1">
          <button type="button" aria-controls={`sidebar-${entry.id}`} aria-expanded={entry.id === mode.id} data-testid={`nav-${entry.id}`}
            data-section={entry.sections[0]!.id} aria-current={entry.id === mode.id && active === entry.sections[0]!.id ? "page" : undefined}
            onClick={() => onMode(entry)} className={cn("flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left font-medium hover:bg-[color-mix(in_oklab,var(--color-foreground)_8%,transparent)]", entry.id === mode.id && "text-tint-400")}>
            <entry.icon className="size-5" />{entry.label}
          </button>
          <div id={`sidebar-${entry.id}`} className="sidebar-sections" inert={entry.id !== mode.id}>
          <div className="min-h-0 overflow-hidden"><ul className="ml-6 space-y-0.5 py-1">
            {entry.sections.slice(1).map((section) => (
              <li key={section.id}><button type="button" onClick={() => onSelect(section.id)}
                data-testid={`${entry.id}-sub-${section.id}`} aria-current={active === section.id ? "page" : undefined}
                className={cn("flex w-full items-center gap-2 rounded-md px-3 py-1.5 text-left text-sm hover:bg-[color-mix(in_oklab,var(--color-foreground)_8%,transparent)]", active === section.id ? "bg-[color-mix(in_oklab,var(--color-foreground)_10%,transparent)] font-medium" : "text-muted-foreground")}>
                {section.label}{badges?.[section.id] ? <CountBadge n={badges[section.id]} /> : null}
              </button></li>
            ))}
          </ul></div></div>
        </div>
      ))}
    </nav>
  );
}

/**
 * Phones: the current mode's sections as a bottom tab bar. Its material is a {@link BarBlur} that
 * tapers above the bar while content is under it. `blur={false}` while the mini player shows: its
 * blur runs on under the tabs instead (one surface), and the tabs sit above it (z-41) so it never
 * blurs their icons. `tint` overrides the bar's tint: "transparent" over a detail page, whose color
 * is already the window's.
 */
export function BottomTabBar({ mode, active, onSelect, badges, blur = true, tint }: SectionNavProps & { blur?: boolean; tint?: string }) {
  const contentBelow = useContentBelow();
  return (
    <nav
      className="fixed inset-x-0 bottom-0 z-[41] pb-[env(safe-area-inset-bottom)]"
      aria-label={`${mode.label} sections`}
      data-testid="bottom-tab-bar"
    >
      {blur && <BarBlur edge="top" overhang={contentBelow} tint={tint} />}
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
