import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { PlaylistDetailResponse } from "@prism/api-client";
import { queryKeys, useAppMutation } from "../../../lib/queries";

/**
 * Runs a playlist change and applies the returned detail to the cache. Errors land in `error`
 * (shown in the open dialog, or under the playlist when none is open).
 */
export function usePlaylistActions(id: string) {
  const qc = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const apply = useAppMutation<PlaylistDetailResponse | void, () => Promise<PlaylistDetailResponse | void>>({
    mutationFn: (fn) => fn(),
    invalidate: [queryKeys.playlists()],
    onSuccess: (data) => {
      setError(null);
      if (data) qc.setQueryData(queryKeys.playlist(id), data);
    },
    onError: (msg) => setError(msg),
  });
  return { run: (fn: () => Promise<PlaylistDetailResponse | void>) => apply.mutate(fn), error, setError };
}

export type PlaylistActions = ReturnType<typeof usePlaylistActions>;
