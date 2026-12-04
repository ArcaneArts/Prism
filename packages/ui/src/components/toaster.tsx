import { X } from "lucide-react";
import { cn } from "../lib/utils";
import { dismissToast, useToasts } from "../lib/toast";

export function Toaster() {
  const toasts = useToasts();
  if (toasts.length === 0) return null;
  return (
    <div
      className="pointer-events-none fixed inset-x-0 z-[80] flex flex-col items-center gap-2 px-3 sm:inset-x-auto sm:right-4 sm:items-end"
      style={{ bottom: "calc(var(--prism-bottom-bar, 0px) + 5.5rem)" }}
      aria-live="polite"
    >
      {toasts.map((t) => (
        <div
          key={t.id}
          className={cn(
            "prism-rise-in pointer-events-auto flex max-w-sm items-start gap-2 rounded-lg border px-3 py-2 text-sm shadow-xl",
            t.tone === "error" ? "border-red-900/70 bg-red-950/95 text-red-100" : "border-border bg-zinc-900/95 text-foreground",
          )}
          role={t.tone === "error" ? "alert" : "status"}
          data-testid="toast"
        >
          <span className="flex-1">{t.text}</span>
          <button type="button" className="text-muted-foreground hover:text-foreground" onClick={() => dismissToast(t.id)} aria-label="Dismiss">
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
