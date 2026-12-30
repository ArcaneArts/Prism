import type { ReactNode } from "react";
import { MediaGrid, Progressive } from "@prism/ui";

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

/** Keep mounted cards paintable. WebKit can otherwise skip a whole row during a quick scroll. */
export function Grid({ testid, children }: { testid?: string; children: ReactNode }) {
  return (
    <MediaGrid className="prism-stagger" data-watch-grid="" data-testid={testid}>
      {children}
    </MediaGrid>
  );
}
