import * as React from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { cn } from "../lib/utils";
import { useEscape, useKeyboardInset, useLatest, useScrollLock, useSwipeToClose } from "../lib/hooks";

const SIZES = {
  sm: "sm:max-w-sm",
  md: "sm:max-w-md",
  lg: "sm:max-w-2xl",
  xl: "sm:max-w-4xl",
} as const;

export interface DialogProps {
  open: boolean;
  onClose: () => void;
  title: React.ReactNode;
  children: React.ReactNode;
  /** Buttons row; usually Cancel + the primary action. */
  footer?: React.ReactNode;
  /** Wraps the body in a <form> so Enter submits. */
  onSubmit?: (e: React.FormEvent<HTMLFormElement>) => void;
  /** Error text shown above the footer. */
  error?: string | null;
  errorTestId?: string;
  closeTestId?: string;
  size?: keyof typeof SIZES;
  /** Extra controls next to the close button. */
  headerActions?: React.ReactNode;
  /**
   * Whether a backdrop tap or (on phones) a swipe down closes it, like Cancel. On by default;
   * turn it off for long multi-field forms, which then close only from Cancel, X or Escape.
   */
  dismissible?: boolean;
  className?: string;
  bodyClassName?: string;
  "data-testid"?: string;
}

/** Below this width the dialog is a bottom flyout (Tailwind's `sm`). */
const FLYOUT_QUERY = "(max-width: 639.98px)";

/**
 * Modal dialog. A bottom flyout on phones (swipe down to close, kept above the keyboard), a
 * centered card on wider screens. Escape, X and the backdrop close it; the first field gets focus
 * on open. The panel's fill and the backdrop define its edge: no border.
 */
export function Dialog({
  open,
  onClose,
  title,
  children,
  footer,
  onSubmit,
  error,
  errorTestId,
  closeTestId,
  size = "md",
  headerActions,
  dismissible = true,
  className,
  bodyClassName,
  ...rest
}: DialogProps) {
  const panelRef = React.useRef<HTMLDivElement>(null);
  const scrollerRef = React.useRef<HTMLDivElement>(null);
  const titleId = React.useId();
  const close = useLatest(onClose);
  useEscape(open, () => close.current());
  useScrollLock(open);
  const keyboardInset = useKeyboardInset(open);
  useSwipeToClose(
    open && dismissible,
    panelRef,
    scrollerRef,
    () => typeof window.matchMedia === "function" && window.matchMedia(FLYOUT_QUERY).matches,
    () => close.current(),
  );

  React.useEffect(() => {
    if (!open) return;
    const first = panelRef.current?.querySelector<HTMLElement>(
      "[data-autofocus], input:not([type=hidden]):not([type=checkbox]):not([disabled]), select, textarea",
    );
    (first ?? panelRef.current)?.focus();
  }, [open]);

  if (!open) return null;

  const body = (
    <>
      {dismissible && <div aria-hidden className="mx-auto mt-2 h-1 w-9 shrink-0 rounded-full bg-muted-foreground/30 sm:hidden" />}
      <div className={cn("flex shrink-0 items-center justify-between gap-3 px-5 pt-4", dismissible && "pt-2 sm:pt-4")}>
        <h2 id={titleId} className="min-w-0 truncate text-base font-semibold">
          {title}
        </h2>
        <div className="-mr-2 flex shrink-0 items-center gap-1">
          {headerActions}
          <button
            type="button"
            onClick={onClose}
            className="rounded-md p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground"
            aria-label="Close"
            data-testid={closeTestId}
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>
      <div
        ref={scrollerRef}
        className={cn("min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain px-5 py-4 sm:max-h-[70vh]", bodyClassName)}
      >
        {children}
      </div>
      {error && (
        <p
          className="mx-5 mb-3 shrink-0 rounded-md border border-danger-edge bg-danger-box px-3 py-2 text-xs text-danger"
          role="alert"
          data-testid={errorTestId ?? "dialog-error"}
        >
          {error}
        </p>
      )}
      {footer && <div className="flex shrink-0 justify-end gap-2 px-5 pb-4 pt-2">{footer}</div>}
    </>
  );

  return createPortal(
    <div
      className="prism-fade-in fixed inset-0 z-[60] flex items-end justify-center bg-black/70 pt-[calc(var(--app-inset-top,env(safe-area-inset-top))+0.5rem)] backdrop-blur-sm sm:items-center sm:p-4 sm:pt-[max(1rem,var(--app-inset-top,env(safe-area-inset-top)))]"
      // With the keyboard up, the flyout sits just above it.
      style={keyboardInset > 0 ? { bottom: keyboardInset } : undefined}
      onPointerDown={(e) => {
        if (dismissible && e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        className={cn(
          "prism-rise-in flex max-h-full w-full flex-col overflow-hidden rounded-t-2xl bg-card text-card-foreground shadow-2xl outline-none sm:rounded-xl",
          keyboardInset > 0 ? "pb-0" : "pb-[env(safe-area-inset-bottom)] sm:pb-0",
          SIZES[size],
          className,
        )}
        data-testid={rest["data-testid"]}
      >
        {onSubmit ? (
          <form
            className="contents"
            onSubmit={(e) => {
              e.preventDefault();
              onSubmit(e);
            }}
          >
            {body}
          </form>
        ) : (
          body
        )}
      </div>
    </div>,
    document.body,
  );
}
