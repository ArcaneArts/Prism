/** `Mistborn, Book 1`, or the series alone when the book's place in it isn't known. */
export function seriesLabel(name?: string | null, index?: number | null): string | null {
  const series = name?.trim();
  if (!series) return null;
  if (index === null || index === undefined || index <= 0) return series;
  return `${series}, Book ${Number.isInteger(index) ? index : index.toFixed(1)}`;
}
