/** Pages shown together: one page, or two side by side in a spread. Indexes in reading order. */
export type ComicView = number[];

/**
 * Groups pages into views. Single mode shows one page at a time. Spread mode shows the cover
 * alone, then pairs; a double-page image (ComicInfo DoublePage, or wider than tall) always
 * stands alone, and the page before it does too rather than pairing across it.
 */
export function comicViews(count: number, spread: boolean, wide: (i: number) => boolean): ComicView[] {
  if (!spread) return Array.from({ length: count }, (_, i) => [i]);
  const views: ComicView[] = [];
  let i = 0;
  while (i < count) {
    if (i === 0 || wide(i) || i + 1 >= count || wide(i + 1)) {
      views.push([i]);
      i += 1;
    } else {
      views.push([i, i + 1]);
      i += 2;
    }
  }
  return views;
}
