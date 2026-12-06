import * as React from "react";
import { ChevronDown } from "lucide-react";
import { cn } from "../lib/utils";

/** Label + control (+ optional hint) stacked. */
export function Field({
  label,
  hint,
  children,
  className,
}: {
  label: React.ReactNode;
  hint?: React.ReactNode;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <label className={cn("block space-y-1.5", className)}>
      <span className="text-xs font-medium text-muted-foreground">{label}</span>
      {children}
      {hint && <span className="block text-xs text-muted-foreground">{hint}</span>}
    </label>
  );
}

export interface SelectProps extends React.SelectHTMLAttributes<HTMLSelectElement> {
  /** Matches the small (h-8) buttons in toolbars. */
  compact?: boolean;
  /**
   * No fill of its own, like an outline button, for selects sitting on a tinted surface (the
   * now-playing sheet) where the field fill would show as a dark slab.
   */
  quiet?: boolean;
}

/** Native select (keeps the OS picker on phones) styled like Input. */
export const Select = React.forwardRef<HTMLSelectElement, SelectProps>(({ className, compact = false, quiet = false, ...props }, ref) => (
  <span className={cn("relative inline-flex w-full", className)}>
    <select
      ref={ref}
      className={cn(
        "w-full appearance-none rounded-md border pl-2.5 pr-8",
        quiet
          ? "border-border bg-transparent hover:bg-accent [&>option]:bg-popover [&>option]:text-popover-foreground"
          : "border-input bg-background shadow-sm",
        "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50",
        compact ? "h-8 text-xs" : "h-9 text-sm",
      )}
      {...props}
    />
    <ChevronDown className="pointer-events-none absolute right-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
  </span>
));
Select.displayName = "Select";

/** Two or more mutually exclusive options as a pill row. */
export function Segmented<T extends string>({
  value,
  onChange,
  options,
  className,
}: {
  value: T;
  onChange: (v: T) => void;
  options: { value: T; label: React.ReactNode; testid?: string }[];
  className?: string;
}) {
  return (
    <div className={cn("inline-flex rounded-lg border border-border bg-background p-0.5", className)} role="radiogroup">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          onClick={() => onChange(o.value)}
          className={cn(
            "rounded-md px-3 py-1.5 text-xs font-medium transition-colors",
            value === o.value ? "bg-secondary text-foreground" : "text-muted-foreground hover:text-foreground",
          )}
          data-testid={o.testid}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

type CheckProps = Omit<React.InputHTMLAttributes<HTMLInputElement>, "type" | "size"> & {
  label?: React.ReactNode;
  hint?: React.ReactNode;
};

/** Checkbox with its label; `data-testid` lands on the input so tests can `check()` it. */
export const Checkbox = React.forwardRef<HTMLInputElement, CheckProps>(({ label, hint, className, title, ...props }, ref) => (
  <label className={cn("inline-flex cursor-pointer items-center gap-2 text-sm", props.disabled && "opacity-50", className)} title={title}>
    <input
      ref={ref}
      type="checkbox"
      className="h-4 w-4 shrink-0 cursor-pointer rounded border-input accent-[var(--color-primary)]"
      {...props}
    />
    {label && (
      <span className="min-w-0">
        {label}
        {hint && <span className="block truncate text-xs text-muted-foreground">{hint}</span>}
      </span>
    )}
  </label>
));
Checkbox.displayName = "Checkbox";

/** On/off toggle. A real checkbox underneath (role="switch"), so forms and tests treat it as one. */
export const Switch = React.forwardRef<HTMLInputElement, CheckProps>(({ label, hint, className, title, ...props }, ref) => (
  <label className={cn("inline-flex cursor-pointer items-center gap-3 text-sm", props.disabled && "opacity-50", className)} title={title}>
    <span className="relative inline-flex h-5 w-9 shrink-0">
      <input ref={ref} type="checkbox" role="switch" className="peer absolute inset-0 z-10 m-0 cursor-pointer opacity-0" {...props} />
      <span className="absolute inset-0 rounded-full bg-control transition-colors peer-checked:bg-primary peer-focus-visible:ring-2 peer-focus-visible:ring-ring" />
      <span className="absolute left-0.5 top-0.5 h-4 w-4 rounded-full bg-white shadow transition-transform peer-checked:translate-x-4" />
    </span>
    {label && (
      <span className="min-w-0">
        {label}
        {hint && <span className="block truncate text-xs text-muted-foreground">{hint}</span>}
      </span>
    )}
  </label>
));
Switch.displayName = "Switch";
