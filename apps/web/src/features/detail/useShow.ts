import { useState } from "react";
import type { MediaItemDetailDto } from "@prism/api-client";
import { useItemChildren } from "../../lib/queries";
import { nextUp } from "./parts";

/**
 * A show's seasons, the open one's episodes and the episode to play next. It opens on the season
 * of that episode, which the worker picks across all of them. Opened `from` an episode or season,
 * it shows that season instead, and an unfinished episode is the one to play.
 */
export function useShow(showId: string | null, detail: MediaItemDetailDto | undefined, from?: { seasonId?: string | null; episodeId?: string | null }) {
  const children = useItemChildren(showId).data;
  // Most shows hold seasons; a few hold their episodes directly.
  const flat = Boolean(children?.length && children.every((c) => c.item_kind === "episode"));
  const seasons = flat ? [] : (children ?? []);
  const [picked, setPicked] = useState<string | null>(from?.seasonId ?? null);
  const seasonId = flat || !detail ? null : (picked ?? detail.next_episode?.parent_id ?? seasons[0]?.id ?? null);
  const seasonEpisodes = useItemChildren(seasonId).data;
  const episodes = flat ? children : seasonEpisodes;
  const opened = from?.episodeId ? episodes?.find((e) => e.id === from.episodeId && !e.progress?.completed) : undefined;
  const waiting = !detail || (from?.episodeId && !episodes);
  // A show of specials only has no next episode of its own.
  const next = waiting ? undefined : (opened ?? detail.next_episode ?? nextUp(episodes));
  return { flat, seasons, seasonId, episodes, next, pickSeason: setPicked };
}
