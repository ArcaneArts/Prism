import { createContext, useContext, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { LucideIcon } from "lucide-react";
import { Button, type ButtonProps } from "@prism/ui";

/** The header element (top right) that the open page renders its actions into. */
export const PageActionsSlot = createContext<HTMLElement | null>(null);

/** Puts the current page's actions (Add folder, New library, ...) in the header, top right. */
export function PageActions({ children }: { children: ReactNode }) {
  const slot = useContext(PageActionsSlot);
  return slot ? createPortal(children, slot) : null;
}

/** Header action: icon + label, icon only on phones. */
export function ActionButton({
  icon: Icon,
  label,
  variant = "default",
  ...props
}: { icon: LucideIcon; label: string } & Omit<ButtonProps, "children">) {
  return (
    <Button size="sm" variant={variant} title={label} aria-label={label} className="px-2.5 sm:px-3" {...props}>
      <Icon className="h-4 w-4" />
      <span className="hidden sm:inline">{label}</span>
    </Button>
  );
}
