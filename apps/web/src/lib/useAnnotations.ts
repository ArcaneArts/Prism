import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { AnnotationDto, CreateAnnotationRequest } from "@prism/api-client";
import { compareAnnotations } from "@prism/player";
import {
  changeNote, createNote, onAnnotationSync, pendingAnnotations, replayAnnotations, restoreSyncedNote, sameEdit,
  type PendingAnnotation,
} from "./annotationSync";
import { confirmedProgressTarget, onProgressProfile } from "./progressSync";
import { prismClient } from "./store";
import { useServerEvent } from "./serverEvents";

const POLL_MS = 30_000;

export function useAnnotations(itemId: string | null) {
  const target = useSyncExternalStore(onProgressProfile, confirmedProgressTarget);
  // Each title and login has its own cursor. A late pull must not restore a just-deleted
  // highlight, replace a local draft or publish another title's annotations.
  const scope = useMemo(() => ({
    disposed: false, denied: false, cursor: null as string | null, pulling: false, again: false, revision: 0,
    rows: new Map<string, AnnotationDto>(),
  }), [target, itemId]);
  const [view, setView] = useState<{
    scope: typeof scope; denied: boolean; annotations: AnnotationDto[]; pending: PendingAnnotation[];
  } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [syncError, setSyncError] = useState<string | null>(null);
  const active = useCallback(
    () => itemId && target && !scope.disposed && target === confirmedProgressTarget(),
    [target, scope, itemId],
  );

  const publish = useCallback(() => {
    if (!target || !itemId || !active()) return;
    if (scope.denied) {
      setView({ scope, denied: true, annotations: [], pending: [] });
      return;
    }
    const pending = pendingAnnotations(target, itemId);
    const rows = new Map(scope.rows);
    for (const { value, remove, conflict } of pending) {
      if (remove && !conflict) rows.delete(value.id);
      else rows.set(value.id, value);
    }
    setView({ scope, denied: false, annotations: [...rows.values()].sort(compareAnnotations), pending });
  }, [active, scope, itemId, target]);

  const pull = useCallback(async () => {
    if (!itemId || !active()) return;
    if (scope.pulling) {
      scope.again = true;
      return;
    }
    scope.pulling = true;
    try {
      do {
        scope.again = false;
        const revision = scope.revision;
        const res = await prismClient.listAnnotations(itemId, scope.cursor);
        if (!active()) return;
        if (revision !== scope.revision) {
          scope.again = true;
          continue;
        }
        scope.denied = false;
        if (!scope.cursor) scope.rows.clear();
        for (const a of res.annotations) {
          if (a.deleted_at) scope.rows.delete(a.id);
          else scope.rows.set(a.id, a);
        }
        scope.cursor = res.server_time;
        setSyncError(null);
        publish();
      } while (scope.again);
    } catch (err) {
      if (!active()) return;
      if (typeof err === "object" && err && "status" in err && (err.status === 403 || err.status === 404)) {
        scope.denied = true;
        scope.cursor = null;
        scope.rows.clear();
      }
      setSyncError("Could not refresh notes. Prism will try again.");
      publish();
    } finally {
      scope.pulling = false;
    }
  }, [itemId, active, scope, publish]);

  useServerEvent(
    (evt) => {
      if (evt.type === "annotations_changed" && evt.item_id === itemId) void pull();
    },
    () => void pull(),
  );

  useEffect(() => {
    setError(null);
    setSyncError(null);
    if (!target || !itemId) return;
    scope.disposed = false;
    const unsubscribe = onAnnotationSync(({ value, conflict }, remote) => {
      if (!active() || value.item_id !== itemId) return;
      if (remote !== undefined) {
        scope.revision++;
        if (remote) scope.rows.set(remote.id, remote);
        else scope.rows.delete(value.id);
        setSyncError(null);
      }
      publish();
      if (conflict) void pull();
    });
    void pull();
    const retry = () => {
      void replayAnnotations();
      void pull();
    };
    const timer = window.setInterval(retry, POLL_MS);
    window.addEventListener("focus", retry);
    return () => {
      scope.disposed = true;
      unsubscribe();
      window.clearInterval(timer);
      window.removeEventListener("focus", retry);
    };
  }, [target, itemId, scope, active, publish, pull]);

  async function write<T>(operation: () => Promise<T>) {
    if (!active()) {
      setError("Wait for your profile to connect, then try again.");
      return null;
    }
    if (scope.denied) return null;
    setError(null);
    try {
      const result = await operation();
      return active() ? result : null;
    } catch (err) {
      if (active()) setError(err instanceof Error ? err.message : "Could not save the note.");
      return null;
    }
  }

  const pending = view?.scope === scope ? view.pending : [];
  return {
    annotations: view?.scope === scope ? view.annotations : [],
    pending,
    owner: target?.owner,
    denied: view?.scope === scope && view.denied,
    create: (req: CreateAnnotationRequest) => write(() => createNote(target!, itemId!, req)),
    update: (a: AnnotationDto, text: string) => write(() => {
      // A draft can sync while the editor is open. Adopt its worker timestamp only
      // if the saved text, kind and color still match what the reader started with.
      const current = scope.rows.get(a.id);
      return changeNote(target!, current && sameEdit(a, current) ? current : a, text);
    }),
    remove: (a: AnnotationDto) => write(() => changeNote(target!, a, null)),
    restoreSynced: (entry: PendingAnnotation) => write(() => restoreSyncedNote(target!, entry)),
    refresh: pull,
    error: error ?? (pending.length ? null : syncError),
  };
}

export type AnnotationsApi = ReturnType<typeof useAnnotations>;

/** Saves text as a downloaded file (Markdown exports). */
export function downloadText(filename: string, text: string, type = "text/markdown;charset=utf-8") {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function slugify(s: string): string {
  const slug = s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
  return slug || "annotations";
}

export const HIGHLIGHT_COLORS = ["yellow", "green", "blue", "pink"] as const;
export type HighlightColor = (typeof HIGHLIGHT_COLORS)[number];
export const HIGHLIGHT_CSS: Record<string, string> = {
  yellow: "rgba(250, 204, 21, 0.38)",
  green: "rgba(74, 222, 128, 0.35)",
  blue: "rgba(96, 165, 250, 0.38)",
  pink: "rgba(244, 114, 182, 0.38)",
};
