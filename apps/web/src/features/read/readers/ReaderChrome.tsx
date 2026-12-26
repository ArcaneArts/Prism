import type { ReactNode } from "react";
import { ArrowLeft, ChevronLeft, ChevronRight, CircleAlert, ShieldCheck } from "lucide-react";
import { Badge, BarBlur, Button, IconButton, cn } from "@prism/ui";

/** The notes panel: beside the page on wide screens, over it on phones (the page would be ~70px wide). */
export const NOTES_PANEL = "absolute inset-y-0 right-0 z-10 w-full shadow-2xl sm:static sm:w-80 sm:shadow-none";

/** What a reader shows until its file is open. */
export const loadingText = (cloudDownload: boolean) => (cloudDownload ? "Downloading from the cloud…" : "Loading…");

/**
 * A reader's top bar: back at the far left, an optional leading control, the title and how the
 * file is delivered, then the reader's own tools. Solid, since the page below is the content and has its own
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
  floating = false,
  overhang = false,
  tint,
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
  /** Float over the scrolling content with progressive edge blur on the bottom edge. */
  floating?: boolean;
  overhang?: boolean;
  tint?: string;
}) {
  return (
    <div
      className={cn(
        "flex h-12 shrink-0 items-center justify-between gap-2 px-2 sm:px-4",
        floating ? "absolute inset-x-0 top-0 z-20" : "bg-background",
      )}
    >
      {floating && <BarBlur edge="bottom" overhang={overhang} tint={tint} />}
      <div className="flex min-w-0 items-center gap-2">
        <IconButton icon={ArrowLeft} label="Back" onClick={onClose} data-testid={closeTestId} />
        {leading}
        <span className="truncate text-sm font-semibold">{title}</span>
        {delivery && (
          <Badge variant={delivery.includes("Encrypted") ? "success" : "secondary"} className="hidden sm:inline-flex" data-testid={deliveryTestId}>
            <ShieldCheck className="mr-1 h-3 w-3" />
            {delivery}
          </Badge>
        )}
        {note && <span className="hidden text-xs opacity-65 md:inline">{note}</span>}
      </div>
      <div className="flex shrink-0 items-center gap-0.5 sm:gap-1">
        {children}
      </div>
    </div>
  );
}

/** Why a book or page couldn't be read, with Retry when another attempt could work. */
export function ReaderError({ message, onRetry, className }: { message: string; onRetry?: () => void; className?: string }) {
  return (
    <div className={cn("mx-auto flex max-w-sm flex-col items-center gap-3 text-center font-sans text-sm", className)} role="alert">
      <CircleAlert className="h-6 w-6 text-destructive" aria-hidden />
      <p>{message}</p>
      {onRetry && <Button onClick={onRetry}>Retry</Button>}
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
  floating = false,
  overhang = false,
  tint,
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
  /** Float over the scrolling content with progressive edge blur on the top edge. */
  floating?: boolean;
  overhang?: boolean;
  tint?: string;
}) {
  return (
    <div
      className={cn(
        "flex h-12 shrink-0 items-center justify-between gap-2 px-2 text-xs sm:px-4",
        floating ? "absolute inset-x-0 bottom-0 z-20" : "bg-background",
      )}
    >
      {floating && <BarBlur edge="top" overhang={overhang} tint={tint} />}
      <Button size="sm" variant="ghost" disabled={!canPrev} onClick={onPrev} data-testid={`${testIdPrefix}-prev-btn`}>
        <ChevronLeft className="h-4 w-4" />
        <span className="hidden sm:inline">Previous {unit.toLowerCase()}</span>
      </Button>
      <span className="min-w-0 truncate text-center opacity-70" data-testid={indicatorTestId}>
        {children}
      </span>
      <Button size="sm" variant="ghost" disabled={!canNext} onClick={onNext} data-testid={`${testIdPrefix}-next-btn`}>
        <span className="hidden sm:inline">Next {unit.toLowerCase()}</span>
        <ChevronRight className="h-4 w-4" />
      </Button>
    </div>
  );
}
