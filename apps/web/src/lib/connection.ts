import { create } from "zustand";

/** A worker restart or a network change is usually over by then. */
const GRACE_MS = 5000;

let timer: number | undefined;

/** Whether the worker has been out of reach for a few seconds, judged by the live updates socket. */
export const useConnection = create<{ away: boolean }>(() => ({ away: false }));

export function connectionLost(): void {
  timer ??= window.setTimeout(() => useConnection.setState({ away: true }), GRACE_MS);
}

export function connectionBack(): void {
  window.clearTimeout(timer);
  timer = undefined;
  if (useConnection.getState().away) useConnection.setState({ away: false });
}
