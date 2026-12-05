import * as React from "react";
import { createPortal } from "react-dom";
import { X } from "lucide-react";
import { cn } from "../lib/utils";
import { useEscape, useLatest, useScrollLock } from "../lib/hooks";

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
  className?: string;
  bodyClassName?: string;
  "data-testid"?: string;
}

/**
 * Modal dialog. Sheet from the bottom on phones, centered card on wider screens.
 * Escape and the backdrop close it; the first field gets focus on open.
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
  className,
  bodyClassName,
  ...rest
}: DialogProps) {
  const panelRef = React.useRef<HTMLDivElement>(null);
  const titleId = React.useId();
  const close = useLatest(onClose);
  useEscape(open, () => close.current());
  useScrollLock(open);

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
      <div className="flex items-center justify-between gap-3 px-5 pt-4">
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
      <div className={cn("max-h-[70vh] space-y-4 overflow-y-auto px-5 py-4", bodyClassName)}>{children}</div>
      {error && (
        <p
          className="mx-5 mb-3 rounded-md border border-danger-edge bg-danger-box px-3 py-2 text-xs text-danger"
          role="alert"
          data-testid={errorTestId ?? "dialog-error"}
        >
          {error}
        </p>
      )}
      {footer && <div className="flex justify-end gap-2 border-t border-border px-5 py-3">{footer}</div>}
    </>
  );

  return createPortal(
    <div
      className="prism-fade-in fixed inset-0 z-[60] flex items-end justify-center bg-black/70 backdrop-blur-sm sm:items-center sm:p-4 sm:pt-[max(1rem,var(--app-inset-top,env(safe-area-inset-top)))]"
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        className={cn(
          "prism-rise-in w-full overflow-hidden rounded-t-2xl border border-border bg-card text-card-foreground shadow-2xl outline-none sm:rounded-xl",
          "pb-[env(safe-area-inset-bottom)] sm:pb-0",
          SIZES[size],
          className,
        )}
        data-testid={rest["data-testid"]}
      >
        {onSubmit ? (
          <form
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
