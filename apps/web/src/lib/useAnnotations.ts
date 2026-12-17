import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { AnnotationDto, CreateAnnotationRequest, UpdateAnnotationRequest } from "@prism/api-client";
import { compareAnnotations } from "@prism/player";
import { prismClient } from "./store";
import { useServerEvent } from "./serverEvents";

/** Fallback for a dropped event socket; changes normally arrive as `annotations_changed`. */
const POLL_MS = 30_000;

/**
 * Highlights / bookmarks / notes for one item, kept in sync across devices: a full fetch, then
 * incremental `since` pulls (edits + tombstones) when another device changes them (an
 * `annotations_changed` event), after local edits, on focus and every 30 s as a fallback.
 */
export function useAnnotations(itemId: string | null) {
  const [byId, setById] = useState<Map<string, AnnotationDto>>(new Map());
  const [error, setError] = useState<string | null>(null);
  const cursor = useRef<string | null>(null);
  const inFlight = useRef(false);

  const merge = useCallback((list: AnnotationDto[]) => {
    if (list.length === 0) return;
    setById((prev) => {
      const next = new Map(prev);
      for (const a of list) {
        const existing = next.get(a.id);
        if (existing && Date.parse(existing.updated_at) > Date.parse(a.updated_at)) continue;
        if (a.deleted_at) next.delete(a.id);
        else next.set(a.id, a);
      }
      return next;
    });
  }, []);

  const pull = useCallback(async () => {
    if (!itemId || inFlight.current) return;
    inFlight.current = true;
    try {
      const res = await prismClient.listAnnotations(itemId, cursor.current);
      if (cursor.current === null) setById(new Map(res.annotations.map((a) => [a.id, a])));
      else merge(res.annotations);
      cursor.current = res.server_time;
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Annotation sync failed");
    } finally {
      inFlight.current = false;
    }
  }, [itemId, merge]);

  useServerEvent(
    (evt) => {
      if (evt.type === "annotations_changed" && evt.item_id === itemId) void pull();
    },
    () => void pull(),
  );

  useEffect(() => {
    cursor.current = null;
    setById(new Map());
    if (!itemId) return;
    void pull();
    const timer = window.setInterval(() => void pull(), POLL_MS);
    const onFocus = () => void pull();
    window.addEventListener("focus", onFocus);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocus);
    };
  }, [itemId, pull]);

  const create = useCallback(
    async (req: CreateAnnotationRequest) => {
      if (!itemId) throw new Error("no item");
      const created = await prismClient.createAnnotation(itemId, req);
      merge([created]);
      return created;
    },
    [itemId, merge]
  );

  const update = useCallback(
    async (id: string, req: UpdateAnnotationRequest) => {
      const updated = await prismClient.updateAnnotation(id, req);
      merge([updated]);
      return updated;
    },
    [merge]
  );

  const remove = useCallback(async (id: string) => {
    await prismClient.deleteAnnotation(id);
    setById((prev) => {
      const next = new Map(prev);
      next.delete(id);
      return next;
    });
  }, []);

  const annotations = useMemo(() => [...byId.values()].sort(compareAnnotations), [byId]);
  return { annotations, create, update, remove, refresh: pull, error };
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
