import * as React from "react";
import { createPortal } from "react-dom";
import { cn } from "../lib/utils";
import { useEscape, useLatest, useScrollLock } from "../lib/hooks";

export interface SheetProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "title"> {
  /** Escape closes it when set (players handle their own keys). */
  onClose?: () => void;
  /** `black` for video, `surface` for readers, `clear` over a native video view (desktop mpv). */
  tone?: "black" | "surface" | "clear";
}

/**
 * Full-screen layer for the video player and the readers: portaled to <body> so headers with
 * backdrop-filter can't trap it, padded for the notch and home indicator, page scroll locked.
 */
export function Sheet({ onClose, tone = "surface", className, children, ...props }: SheetProps) {
  const close = useLatest(onClose);
  useEscape(Boolean(onClose), () => close.current?.());
  useScrollLock(true);
  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      className={cn(
        "prism-fade-in fixed inset-0 z-50 flex flex-col pt-[var(--app-inset-top,env(safe-area-inset-top))] pb-[env(safe-area-inset-bottom)]",
        tone === "black" ? "bg-black text-white" : tone === "clear" ? "bg-transparent text-white" : "bg-popover text-foreground",
        className,
      )}
      {...props}
    >
      {children}
    </div>,
    document.body,
  );
}
