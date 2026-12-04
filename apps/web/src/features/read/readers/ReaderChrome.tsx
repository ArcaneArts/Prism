import type { ReactNode } from "react";
import { ChevronLeft, ChevronRight, ShieldCheck, X } from "lucide-react";
import { Badge, Button, IconButton } from "@prism/ui";

/** The notes panel: beside the page on wide screens, over it on phones (the page would be ~70px wide). */
export const NOTES_PANEL = "absolute inset-y-0 right-0 z-10 w-full shadow-2xl sm:static sm:w-80 sm:shadow-none";

/**
 * A reader's top bar: optional leading control, the title and how the file is delivered, the
 * reader's own tools, then close. Solid, since the page below is the content and has its own
 * background; effects stay paused while a reader is open (EffectsProvider in App).
 */
export function ReaderBar({
  title,
  delivery,
  deliveryTestId,
  note,
  leading,
  children,
  onClose,
  closeTestId,
}: {
  title: string;
  delivery: string;
  deliveryTestId: string;
  /** Small muted text after the badge on wide screens. */
  note?: string;
  leading?: ReactNode;
  children: ReactNode;
  onClose: () => void;
  closeTestId: string;
}) {
  return (
    <div className="flex h-12 shrink-0 items-center justify-between gap-2 bg-background px-2 sm:px-4">
      <div className="flex min-w-0 items-center gap-2">
        {leading}
        <span className="truncate text-sm font-semibold">{title}</span>
        {delivery && (
          <Badge variant={delivery.includes("Encrypted") ? "success" : "secondary"} className="hidden sm:inline-flex" data-testid={deliveryTestId}>
            <ShieldCheck className="mr-1 h-3 w-3" />
            {delivery}
          </Badge>
        )}
        {note && <span className="hidden text-xs text-muted-foreground md:inline">{note}</span>}
      </div>
      <div className="flex shrink-0 items-center gap-0.5 sm:gap-1">
        {children}
        <IconButton icon={X} label="Close" onClick={onClose} data-testid={closeTestId} />
      </div>
    </div>
  );
}

/** Previous / position / next along the bottom of a reader. */
export function ReaderFooter({
  unit,
  canPrev,
  canNext,
  onPrev,
  onNext,
  testIdPrefix,
  children,
  indicatorTestId,
}: {
  /** "Chapter" or "Page". */
  unit: string;
  canPrev: boolean;
  canNext: boolean;
  onPrev: () => void;
  onNext: () => void;
  testIdPrefix: string;
  indicatorTestId: string;
  children: ReactNode;
}) {
  return (
    <div className="flex h-12 shrink-0 items-center justify-between gap-2 bg-background px-2 text-xs sm:px-4">
      <Button size="sm" variant="ghost" disabled={!canPrev} onClick={onPrev} data-testid={`${testIdPrefix}-prev-btn`}>
        <ChevronLeft className="h-4 w-4" />
        <span className="hidden sm:inline">Previous {unit.toLowerCase()}</span>
      </Button>
      <span className="min-w-0 truncate text-center text-muted-foreground" data-testid={indicatorTestId}>
        {children}
      </span>
      <Button size="sm" variant="ghost" disabled={!canNext} onClick={onNext} data-testid={`${testIdPrefix}-next-btn`}>
        <span className="hidden sm:inline">Next {unit.toLowerCase()}</span>
        <ChevronRight className="h-4 w-4" />
      </Button>
    </div>
  );
}
