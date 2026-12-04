import { useSyncExternalStore } from "react";

export interface Toast {
  id: number;
  text: string;
  tone: "info" | "error";
}

let toasts: Toast[] = [];
let nextId = 1;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

/** Shows a short message in the corner; errors stay a little longer. */
export function toast(text: string, tone: Toast["tone"] = "info") {
  const id = nextId++;
  toasts = [...toasts, { id, text, tone }].slice(-4);
  emit();
  setTimeout(() => dismissToast(id), tone === "error" ? 7000 : 3500);
}

export function dismissToast(id: number) {
  toasts = toasts.filter((t) => t.id !== id);
  emit();
}

export function useToasts(): Toast[] {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => toasts,
  );
}

/** Message from a failed request (the worker's `message` when it sent one). */
export function errorText(err: unknown): string {
  if (!(err instanceof Error) || !err.message) return "Request failed";
  return err.message.replace(/^bad request:\s*/i, "");
}
