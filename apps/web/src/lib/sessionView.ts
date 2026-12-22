import { QueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { useAudioStore } from "./audioStore";
import { useDetailStore } from "./detailStore";
import { publishMediaSession } from "./mediaSession";
import { prismClient, useAuthStore } from "./store";

const newView = (generation: number) => ({
  generation,
  session: prismClient.sessionSignal,
  queries: new QueryClient(),
});

export const useSessionView = create(() => newView(0));

useAuthStore.subscribe(() => {
  const previous = useSessionView.getState();
  if (!previous.session.aborted) return;
  previous.queries.clear();
  useAudioStore.setState(useAudioStore.getInitialState(), true);
  useDetailStore.setState(useDetailStore.getInitialState(), true);
  publishMediaSession(null);
  useSessionView.setState(newView(previous.generation + 1));
});
