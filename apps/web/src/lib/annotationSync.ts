import type { AnnotationDto, CreateAnnotationRequest } from "@prism/api-client";
import { isRetryableProgressError, type ProgressTarget } from "@prism/player";
import { confirmedProgressTarget } from "./progressSync";
import { prismClient } from "./store";

// A draft belongs to the server, account and profile that wrote it. Separate keys let other
// tabs edit unrelated notes without replacing a whole queue.
export interface PendingAnnotation {
  value: AnnotationDto;
  /** The exact revision the reader edited. Null until a create is acknowledged. */
  revision: string | null;
  remove: boolean;
  conflict?: boolean;
}

const prefix = (target: ProgressTarget) => "prism_annotation_v1:" + target.owner + ":";
const key = (target: ProgressTarget, id: string) => prefix(target) + id;
type Listener = (entry: PendingAnnotation, remote?: AnnotationDto | null) => void;
const subscribers = new Set<Listener>();

export function onAnnotationSync(listener: Listener) {
  subscribers.add(listener);
  return () => { subscribers.delete(listener); };
}

function active(target: ProgressTarget) {
  const current = confirmedProgressTarget();
  return current?.signal === target.signal && current.owner === target.owner && !target.signal.aborted;
}

function notify(target: ProgressTarget, entry: PendingAnnotation, remote?: AnnotationDto | null) {
  if (active(target)) for (const listener of subscribers) listener(entry, remote);
}

export function pendingAnnotations(target: ProgressTarget, item?: string): PendingAnnotation[] {
  const pending: PendingAnnotation[] = [];
  try {
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (!k?.startsWith(prefix(target))) continue;
      try {
        const entry: PendingAnnotation = JSON.parse(localStorage.getItem(k)!);
        if (k === key(target, entry.value.id) && (!item || entry.value.item_id === item)) pending.push(entry);
      } catch { /* Leave an unreadable entry alone. Other books can still sync. */ }
    }
  } catch { /* Storage may be disabled. Online editing still works. */ }
  return pending;
}

export function sameEdit(a: AnnotationDto, b: AnnotationDto) {
  return a.kind === b.kind && (a.color ?? null) === (b.color ?? null)
    && (a.note_markdown ?? null) === (b.note_markdown ?? null);
}

async function findRemote({ id, item_id }: AnnotationDto) {
  const { annotations } = await prismClient.listAnnotations(item_id);
  return annotations.find((row) => row.id === id) ?? null;
}

async function deliver(target: ProgressTarget, entry: PendingAnnotation): Promise<AnnotationDto | null> {
  const { value, remove } = entry;
  const { id, item_id: item, kind, locator, chapter_title, selected_text, color, note_markdown } = value;
  let revision = entry.revision;
  if (!revision && remove) {
    // Don't send the text of a draft that was deleted before it ever reached the worker.
    const current = await findRemote(value);
    if (!current) return null;
    revision = current.created_at;
  } else if (!revision) {
    const created = await prismClient.createAnnotation(item, {
      client_id: id, expected_profile_key: target.profileKey,
      kind, locator, chapter_title, selected_text, color, note_markdown,
    });
    if (created.deleted_at) throw new RevisionConflict();
    if (sameEdit(created, value) || created.id !== id) return created;
    // A highlight arrived, its reply was lost, then the user added a note offline.
    // Only edit that original revision. Never update a later edit from another reader.
    revision = created.created_at;
  }
  if (!active(target)) throw new Error("The active profile changed.");
  if (remove) {
    await prismClient.deleteAnnotation(id, revision);
    return null;
  }
  return prismClient.updateAnnotation(id, { kind, color, note_markdown, expected_updated_at: revision });
}

class RevisionConflict extends Error {
  status = 409;
}

function conflictError(error: unknown) {
  return typeof error === "object" && error && "status" in error && (error.status === 409 || error.status === 404);
}

function store(target: ProgressTarget, entry: PendingAnnotation) {
  try {
    localStorage.setItem(key(target, entry.value.id), JSON.stringify(entry));
  } catch {
    throw new Error("Could not save on this device. Free up space or reconnect and try again.");
  }
  notify(target, entry);
}

async function save(target: ProgressTarget, entry: PendingAnnotation): Promise<AnnotationDto | null> {
  if (!active(target)) throw new Error("The active profile changed.");
  const { value } = entry;
  const previous = pendingAnnotations(target, value.item_id).find((e) => e.value.id === value.id);
  if (previous) {
    if (previous.conflict) throw new Error("Resolve the conflict before editing this note.");
    entry.revision = previous.revision;
  } else {
    try {
      const remote = await deliver(target, entry);
      notify(target, entry, remote);
      return remote;
    } catch (err) {
      if (!active(target)) throw err;
      if (conflictError(err)) entry.conflict = true;
      else if (!isRetryableProgressError(err)) throw err;
    }
  }
  store(target, entry);
  if (previous) void replayAnnotations();
  return entry.remove ? null : value;
}

// randomUUID is restricted to secure contexts. Plain HTTP LAN clients still have getRandomValues.
function annotationId() {
  if (crypto.randomUUID) return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 15) | 64;
  bytes[8] = (bytes[8]! & 63) | 128;
  const hex = Array.from(bytes, (n) => n.toString(16).padStart(2, "0")).join("");
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join("-");
}

export function createNote(target: ProgressTarget, item: string, req: CreateAnnotationRequest) {
  const now = new Date().toISOString();
  return save(target, {
    value: { ...req, id: annotationId(), item_id: item, created_at: now, updated_at: now },
    revision: null, remove: false,
  });
}

export function changeNote(target: ProgressTarget, value: AnnotationDto, text: string | null) {
  const changed = text === null ? value : { ...value, note_markdown: text };
  return save(target, { value: changed, revision: value.updated_at, remove: text === null });
}

export async function restoreSyncedNote(target: ProgressTarget, entry: PendingAnnotation) {
  if (!active(target) || !entry.conflict) return;
  // Confirm the worker's version is accessible before discarding the only local copy.
  const remote = await findRemote(entry.value);
  const k = key(target, entry.value.id);
  if (active(target) && localStorage.getItem(k) === JSON.stringify(entry)) {
    localStorage.removeItem(k);
    notify(target, entry, remote);
  }
}

const running = new WeakMap<AbortSignal, Promise<void>>();

export async function replayAnnotations() {
  const target = confirmedProgressTarget();
  if (!target) return;
  const current = running.get(target.signal);
  if (current) return current;
  const replay = flush(target).finally(() => running.delete(target.signal));
  running.set(target.signal, replay);
  return replay;
}

async function flush(target: ProgressTarget) {
  const queue = pendingAnnotations(target);
  for (const entry of queue) {
    if (!active(target)) return;
    if (entry.conflict) continue;
    const storageKey = key(target, entry.value.id);
    const original = JSON.stringify(entry);
    let remote: AnnotationDto | null;
    let conflict = false;
    try {
      if (localStorage.getItem(storageKey) !== original) continue;
      remote = await deliver(target, entry);
    } catch (err) {
      if (!active(target) || isRetryableProgressError(err)) return;
      // A PATCH or DELETE may already have succeeded before its response was lost.
      try {
        remote = await findRemote(entry.value);
        conflict = entry.remove ? !!remote : !remote || !sameEdit(remote, entry.value);
      } catch (readError) {
        if (isRetryableProgressError(readError)) continue;
        remote = null;
        conflict = true;
      }
    }
    if (!active(target)) return;
    try {
      const latest = localStorage.getItem(storageKey);
      if (latest !== original) {
        // The reader kept editing during this request. Only advance a draft based on the
        // same revision we just saved, never one resolved by a different tab.
        if (latest && !conflict && remote) {
          const next: PendingAnnotation = JSON.parse(latest);
          if (!next.conflict && next.revision === entry.revision && next.value.id === remote.id
              && next.value.item_id === remote.item_id) {
            next.revision = remote.updated_at;
            next.value.updated_at = remote.updated_at;
            store(target, next);
            queue.push(next);
          }
        }
        continue;
      }
      if (conflict) store(target, { ...entry, conflict });
      else {
        localStorage.removeItem(storageKey);
        notify(target, entry, remote);
      }
    } catch { /* Keep the original until storage becomes available again. */ }
  }
}
