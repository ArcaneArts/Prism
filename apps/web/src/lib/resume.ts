import type { MediaItemSummaryDto } from "@prism/api-client";

/** Where Play starts a title: its saved spot, or the top once it's finished. */
export function resumeAtMs({ progress }: Pick<MediaItemSummaryDto, "progress">): number {
  return progress && !progress.completed ? progress.position_ms : 0;
}

/** How full a title's progress bar is, 0 to 1. A finished title has none. */
export function resumeShare({ progress }: Pick<MediaItemSummaryDto, "progress">): number {
  return progress && !progress.completed ? progress.percent_complete : 0;
}
