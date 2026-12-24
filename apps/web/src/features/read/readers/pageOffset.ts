import type { EbookLocatorDto } from "@prism/api-client";

/** scroll_pct counts whole pages before this one plus the visible offset into it.
 * Earlier readers always stored the page's end. Treat that as the top, even after f32 rounding. */
export function pageOffset(locator: EbookLocatorDto | null | undefined): number {
  const { page_number: page, total_pages: total, scroll_pct: pct } = locator ?? {};
  if (!page || !total || pct == null || Math.fround(pct) === Math.fround(page / total)) return 0;
  const fraction = pct * total - (page - 1);
  return fraction > 0 && fraction < 1 ? fraction : 0;
}
