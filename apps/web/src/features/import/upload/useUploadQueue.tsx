import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { IdentifyCandidateDto, UploadTargetDto } from "@prism/api-client";
import { invalidateMediaHomes } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { droppedFiles, pickedFiles, preventFileNavigation, type UploadSelection } from "./uploadSelection";
import { filePool } from "./filePool";
import { uploadFile, type TransferState } from "./uploadFile";

export interface StagedFile {
  id: string;
  file: File;
  relativePath: string;
  state: TransferState | { status: "probing" | "identified" | "unidentified" | "queued" | "done" }
    | { status: "unreadable"; message: string };
  match: IdentifyCandidateDto | null;
  allowUnidentified: boolean;
}

const QueueContext = createContext<ReturnType<typeof useQueueState> | null>(null);

export function UploadQueueProvider({ children }: { children: ReactNode }) {
  const queue = useQueueState();
  return <QueueContext.Provider value={queue}>{children}</QueueContext.Provider>;
}

export function useUploadQueue() {
  const queue = useContext(QueueContext);
  if (!queue) throw new Error("UploadSection needs an UploadQueueProvider");
  return queue;
}

/**
 * The upload queue. Files are identified from their names before a single byte is sent; an
 * unidentified file only uploads once someone identifies it or allows it through.
 */
function useQueueState() {
  const qc = useQueryClient();
  const [queue, setQueue] = useState<StagedFile[]>([]);
  const [choice, setChoice] = useState<UploadTargetDto>();
  const [uploading, setUploading] = useState(false);
  const [collecting, setCollecting] = useState(false);
  const [selectionError, setSelectionError] = useState("");
  const [probes] = useState(() => filePool(4));
  const [transfers] = useState(() => filePool(2));
  const nextId = useRef(0);

  const lifetime = useRef<AbortController | null>(null);
  useLayoutEffect(() => {
    const controller = new AbortController();
    lifetime.current = controller;
    const stop = () => {
      probes.clear();
      transfers.clear();
      controller.abort();
      lifetime.current = null;
    };
    window.addEventListener("dragover", preventFileNavigation);
    window.addEventListener("drop", preventFileNavigation);
    const unsubscribe = useAuthStore.subscribe((current, previous) => {
      if (current.user?.id !== previous.user?.id || current.serverUrl !== previous.serverUrl
        || current.workerId !== previous.workerId) stop();
    });
    return () => {
      window.removeEventListener("dragover", preventFileNavigation);
      window.removeEventListener("drop", preventFileNavigation);
      unsubscribe();
      stop();
    };
  }, [probes, transfers]);

  const patch = (id: string, change: Partial<StagedFile>) =>
    setQueue((prev) => prev.map((q) => (q.id === id ? { ...q, ...change } : q)));

  async function add(source: FileList | DataTransfer | null) {
    const signal = lifetime.current?.signal;
    if (!signal || !source || collecting || uploading) return;
    setSelectionError("");
    let files: UploadSelection[];
    if ("items" in source) {
      setCollecting(true);
      try {
        files = await droppedFiles(source, signal);
        if (signal.aborted) return;
      } catch {
        if (!signal.aborted) setSelectionError("Couldn’t read the drop. Try Add files or Add folder.");
        return;
      } finally {
        if (!signal.aborted) setCollecting(false);
      }
    } else {
      files = pickedFiles(source);
    }
    if (!files.length) {
      setSelectionError("No visible files found in the selection.");
      return;
    }
    const staged: StagedFile[] = files.map(({ file, relativePath }) => ({
      id: String(nextId.current++),
      file,
      relativePath,
      state: { status: "probing" },
      match: null,
      allowUnidentified: false,
    }));
    setQueue((prev) => [...prev, ...staged]);
    await probes.run(staged, async (entry) => {
      try {
        const probe = await prismClient.identifyProbe({
          filename: entry.file.name,
          relative_path: entry.relativePath,
          size_bytes: entry.file.size,
          opensubtitles_hash: null,
          hint_kind: null,
        }, signal);
        const match = probe.confident_match ?? null;
        // The podcast probe only recognizes the path. Let the worker read the episode
        // and show after upload instead of locking the filename as a manual title.
        if (!signal.aborted) patch(entry.id, {
          state: { status: match ? "identified" : "unidentified" },
          match: match?.provider === "prism_podcast" ? null : match,
        });
      } catch {
        if (!signal.aborted) patch(entry.id, { state: { status: "unidentified" } });
      }
    });
  }

  const ready = queue.filter(({ state, allowUnidentified }) => state.status === "identified" || (state.status === "unidentified" && allowUnidentified));
  const blocked = queue.filter(({ state, allowUnidentified }) => state.status === "unidentified" && !allowUnidentified);
  const paused = queue.some(({ state }) => state.status === "error") && !queue.some(({ state }) =>
    ["uploading", "waiting", "queued", "finishing", "cancelling"].includes(state.status));

  function remove(id: string) {
    probes.remove(id);
    transfers.remove(id);
    setQueue(prev => prev.filter(entry => entry.id !== id));
  }

  async function uploadAll(target: UploadTargetDto) {
    const signal = lifetime.current?.signal;
    if (!signal || uploading || ready.length === 0) return;
    setUploading(true);
    const selected = new Set(ready.map(entry => entry.id));
    setQueue(prev => prev.map(entry => selected.has(entry.id) ? { ...entry, state: { status: "queued" } } : entry));
    try {
      await transfers.run(ready, async (entry, pause) => {
        try {
          const relativePath = await uploadFile({
            file: entry.file, relativePath: entry.relativePath, match: entry.match, target, signal, pause,
            report: state => patch(entry.id, { state }),
          });
          if (signal.aborted) return;
          if (relativePath === null) remove(entry.id);
          else patch(entry.id, { state: { status: "done" }, relativePath });
        } catch (err) {
          if (!signal.aborted) patch(entry.id, { state: {
            status: "unreadable", message: err instanceof Error ? err.message : "Couldn't read this file. Add it again.",
          } });
        }
      });
      if (!signal.aborted) await invalidateMediaHomes(qc, true);
    } finally {
      if (!signal.aborted) setUploading(false);
    }
  }

  return {
    queue,
    choice,
    setChoice,
    paused,
    ready,
    blocked,
    uploading,
    collecting,
    selectionError,
    add,
    uploadAll,
    identify: (id: string, match: IdentifyCandidateDto) => patch(id, { state: { status: "identified" }, match }),
    allowUnidentified: (id: string, allow: boolean) => patch(id, { allowUnidentified: allow }),
    remove,
  };
}
