export interface EpisodeCandidate {
  readonly id: string;
  readonly title: string;
  readonly season_number?: number | null;
  readonly episode_number?: number | null;
}

function compareEpisodes(a: EpisodeCandidate, b: EpisodeCandidate): number {
  const sa = a.season_number ?? 0;
  const sb = b.season_number ?? 0;
  if (sa !== sb) return sa - sb;
  const ea = a.episode_number ?? 0;
  const eb = b.episode_number ?? 0;
  if (ea !== eb) return ea - eb;
  return a.title.localeCompare(b.title);
}

/**
 * Picks the next episode after `currentId` inside its season, falling through to the first
 * episode of the next season when `currentId` is the season finale.
 */
export function findNextEpisode<T extends EpisodeCandidate>(
  currentId: string,
  seasonEpisodes: readonly T[],
  nextSeasonEpisodes: readonly T[] = [],
): T | null {
  const sorted = [...seasonEpisodes].sort(compareEpisodes);
  const idx = sorted.findIndex((e) => e.id === currentId);
  if (idx >= 0 && idx + 1 < sorted.length) {
    return sorted[idx + 1] ?? null;
  }
  if (idx >= 0 && nextSeasonEpisodes.length > 0) {
    const nextSorted = [...nextSeasonEpisodes].sort(compareEpisodes);
    return nextSorted[0] ?? null;
  }
  return null;
}
