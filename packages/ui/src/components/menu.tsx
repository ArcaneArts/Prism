import * as React from "react";
import { createPortal } from "react-dom";
import { Check } from "lucide-react";
import { cn } from "../lib/utils";
import { useEscape, useOutsidePointer } from "../lib/hooks";

interface MenuContextValue {
  close: () => void;
}
const MenuContext = React.createContext<MenuContextValue | null>(null);

export interface MenuTriggerProps {
  onClick: (e: React.MouseEvent) => void;
  "aria-haspopup": "menu";
  "aria-expanded": boolean;
  ref: React.Ref<HTMLButtonElement>;
}

export interface MenuProps {
  /** Renders the button that opens the menu; spread the props onto it. */
  trigger: (props: MenuTriggerProps, open: boolean) => React.ReactNode;
  children: React.ReactNode;
  align?: "start" | "end";
  /** Panel width in px. */
  width?: number;
  className?: string;
  onOpenChange?: (open: boolean) => void;
  "data-testid"?: string;
}

/**
 * Dropdown anchored to its trigger. Portaled with fixed positioning so cards with overflow
 * hidden and headers with backdrop-filter can't clip it. Arrow keys move between items.
 */
export function Menu({ trigger, children, align = "start", width = 224, className, onOpenChange, ...rest }: MenuProps) {
  const [open, setOpenState] = React.useState(false);
  const [pos, setPos] = React.useState<{ top: number; left: number; up: boolean; room: number } | null>(null);
  const triggerRef = React.useRef<HTMLButtonElement>(null);
  const panelRef = React.useRef<HTMLDivElement>(null);

  const setOpen = React.useCallback(
    (next: boolean) => {
      setOpenState(next);
      onOpenChange?.(next);
    },
    [onOpenChange],
  );
  const close = React.useCallback(() => setOpen(false), [setOpen]);

  const place = React.useCallback(() => {
    const r = triggerRef.current?.getBoundingClientRect();
    if (!r) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const left = Math.max(8, Math.min(vw - width - 8, align === "end" ? r.right - width : r.left));
    // Opens upward when there's little room below and more above; either way it scrolls inside
    // the room it has rather than running off the screen.
    const below = vh - r.bottom - 12;
    const above = r.top - 12;
    const up = below < 240 && above > below;
    setPos({ top: up ? r.top - 4 : r.bottom + 4, left, up, room: Math.max(120, up ? above : below) });
  }, [align, width]);

  React.useLayoutEffect(() => {
    if (!open) return;
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open, place]);

  useEscape(open, () => {
    close();
    triggerRef.current?.focus();
  });
  useOutsidePointer(open, [triggerRef, panelRef], close);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const items = Array.from(panelRef.current?.querySelectorAll<HTMLElement>('[role^="menuitem"]:not([disabled])') ?? []);
    const i = items.indexOf(document.activeElement as HTMLElement);
    const next = e.key === "ArrowDown" ? (i + 1) % items.length : (i - 1 + items.length) % items.length;
    items[next]?.focus();
  };

  return (
    <>
      {trigger(
        {
          ref: triggerRef,
          onClick: (e) => {
            e.stopPropagation();
            setOpen(!open);
          },
          "aria-haspopup": "menu",
          "aria-expanded": open,
        },
        open,
      )}
      {open &&
        pos &&
        createPortal(
          <MenuContext.Provider value={{ close }}>
            <div
              ref={panelRef}
              role="menu"
              onKeyDown={onKeyDown}
              style={{
                position: "fixed",
                left: pos.left,
                width,
                maxHeight: `min(60vh, ${pos.room}px)`,
                ...(pos.up ? { bottom: window.innerHeight - pos.top } : { top: pos.top }),
              }}
              className={cn(
                "prism-pop-in z-[70] max-h-[60vh] overflow-y-auto rounded-xl border border-zinc-800 bg-zinc-950/95 p-1 shadow-2xl backdrop-blur-md",
                className,
              )}
              data-testid={rest["data-testid"]}
            >
              {children}
            </div>
          </MenuContext.Provider>,
          document.body,
        )}
    </>
  );
}

export interface MenuItemProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "onSelect"> {
  icon?: React.ComponentType<{ className?: string; style?: React.CSSProperties }>;
  iconColor?: string;
  /** Drawn in place of `icon` (an avatar, say). */
  leading?: React.ReactNode;
  /** Shows a check mark (current choice). */
  selected?: boolean;
  /** Keep the menu open after choosing (toggles). */
  keepOpen?: boolean;
  onSelect?: () => void;
  trailing?: React.ReactNode;
  tone?: "default" | "danger";
}

export function MenuItem({ icon: Icon, iconColor, leading, selected, keepOpen, onSelect, trailing, tone, className, children, ...props }: MenuItemProps) {
  const ctx = React.useContext(MenuContext);
  return (
    <button
      type="button"
      role={selected === undefined ? "menuitem" : "menuitemradio"}
      aria-checked={selected}
      className={cn(
        "flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left text-sm outline-none transition-colors",
        "hover:bg-zinc-800/80 focus-visible:bg-zinc-800/80 disabled:opacity-50",
        selected && "text-tint-300",
        tone === "danger" && "text-red-300",
        className,
      )}
      onClick={(e) => {
        e.stopPropagation();
        onSelect?.();
        if (!keepOpen) ctx?.close();
      }}
      {...props}
    >
      {leading ?? (Icon && <Icon className="h-4 w-4 shrink-0" style={iconColor ? { color: iconColor } : undefined} />)}
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {trailing}
      {selected && <Check className="h-4 w-4 shrink-0" />}
    </button>
  );
}

export function MenuLabel({ children }: { children: React.ReactNode }) {
  return <div className="px-3 pb-1 pt-2 text-[11px] font-medium uppercase tracking-wide text-muted-foreground">{children}</div>;
}

export function MenuSeparator() {
  return <div className="my-1 h-px bg-zinc-800" role="separator" />;
}
