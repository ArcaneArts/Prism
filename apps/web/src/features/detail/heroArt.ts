/**
 * Whether a backdrop can fill a detail hero: wider than tall, and big enough that stretching it
 * across the window doesn't turn it to mush (a poster served as a backdrop, a thumbnail-sized
 * still). Anything else shows as the cover over a blur of itself instead.
 */
export function backdropFits(naturalWidth: number, naturalHeight: number, viewportWidth: number): boolean {
  if (!(naturalWidth > 0 && naturalHeight > 0)) return false;
  const landscape = naturalWidth >= naturalHeight * 1.2;
  const sharpEnough = naturalWidth >= Math.min(1280, viewportWidth * 0.4);
  return landscape && sharpEnough;
}
