import type { ReactNode } from "react";
import { Progressive } from "@prism/ui";

/** One horizontally scrolling shelf of posters. */
export function Row({ title, testid, action, children }: { title: string; testid?: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="space-y-3" data-testid={testid}>
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-lg font-semibold">{title}</h2>
        {action}
      </div>
      <div className="prism-stagger -mx-3 flex snap-x gap-3 overflow-x-auto px-3 pb-2 md:mx-0 md:px-0 [&>*]:w-32 [&>*]:shrink-0 [&>*]:snap-start sm:[&>*]:w-40">
        <Progressive first={8}>{children}</Progressive>
      </div>
    </section>
  );
}

/**
 * A poster grid. Cards off screen skip layout and paint (`content-visibility`), so a grid of
 * thousands scrolls like one of dozens.
 */
export function Grid({ testid, children }: { testid?: string; children: ReactNode }) {
  return (
    <div
      className="prism-stagger grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6 [&>*]:[contain-intrinsic-size:auto_18rem] [&>*]:[content-visibility:auto]"
      data-testid={testid}
    >
      <Progressive first={18} step={12}>{children}</Progressive>
    </div>
  );
}
