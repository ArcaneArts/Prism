import * as React from "react";
import { Button, type ButtonProps } from "./button";
import { cn } from "../lib/utils";

export interface IconButtonProps extends Omit<ButtonProps, "children" | "size"> {
  icon: React.ComponentType<{ className?: string }>;
  /** Accessible name and tooltip. */
  label: string;
  size?: "sm" | "md";
  /** Highlights the icon in the accent color (toggled on). */
  active?: boolean;
}

/** Square icon-only button; `label` is required so every icon has a name. */
export const IconButton = React.forwardRef<HTMLButtonElement, IconButtonProps>(
  ({ icon: Icon, label, size = "md", active, variant = "ghost", className, ...props }, ref) => (
    <Button
      ref={ref}
      variant={variant}
      size="icon"
      title={label}
      aria-label={label}
      aria-pressed={active}
      className={cn(size === "sm" ? "h-8 w-8" : "h-9 w-9", active && "text-primary", className)}
      {...props}
    >
      <Icon className="h-4 w-4" />
    </Button>
  ),
);
IconButton.displayName = "IconButton";
