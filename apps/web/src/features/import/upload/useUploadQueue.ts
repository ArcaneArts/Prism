import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { IdentifyCandidateDto, UploadTargetDto } from "@prism/api-client";
import { invalidateMediaHomes } from "../../../lib/queries";
import { prismClient, useAuthStore } from "../../../lib/store";
import { filePool } from "./filePool";
import { uploadFile } from "./uploadFile";

export interface StagedFile {
  id: string;
  file: File;
  relativePath: string;
  status: "probing" | "identified" | "unidentified" | "queued" | "uploading" | "done" | "error";
  match: IdentifyCandidateDto | null;
  allowUnidentified: boolean;
  progressPct: number;
  error?: string;
}

/**
 * The upload queue. Files are identified from their names before a single byte is sent; an
 * unidentified file only uploads once someone identifies it or allows it through.
 */
export function useUploadQueue() {
  const qc = useQueryClient();
  const [queue, setQueue] = useState<StagedFile[]>([]);
  const [uploading, setUploading] = useState(false);
  const [probes] = useState(() => filePool(4));
  const [transfers] = useState(() => filePool(2));
  const nextId = useRef(0);

  useEffect(() => () => probes.clear(), [probes]);

  const patch = (id: string, change: Partial<StagedFile>) =>
    setQueue((prev) => prev.map((q) => (q.id === id ? { ...q, ...change } : q)));

  async function add(fileList: FileList | null) {
    if (!fileList || fileList.length === 0) return;
    const staged: StagedFile[] = Array.from(fileList).map((file) => ({
      id: String(nextId.current++),
      file,
      relativePath: (file.webkitRelativePath || file.name).replace(/^\/+/, ""),
      status: "probing",
      match: null,
      allowUnidentified: false,
      progressPct: 0,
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
        });
        const match = probe.confident_match ?? null;
        patch(entry.id, { status: match ? "identified" : "unidentified", match });
      } catch {
        patch(entry.id, { status: "unidentified" });
      }
    });
  }

  const ready = queue.filter((q) => q.status === "identified" || (q.status === "unidentified" && q.allowUnidentified));
  const blocked = queue.filter((q) => q.status === "unidentified" && !q.allowUnidentified);

  async function uploadAll(target: UploadTargetDto) {
    if (uploading || ready.length === 0) return;
    setUploading(true);
    const selected = new Set(ready.map(entry => entry.id));
    setQueue(prev => prev.map(entry => selected.has(entry.id) ? { ...entry, status: "queued" } : entry));
    const unsubscribe = useAuthStore.subscribe((current, previous) => {
      if (current.user?.id !== previous.user?.id || current.serverUrl !== previous.serverUrl) transfers.clear();
    });
    try {
      await transfers.run(ready, async (entry) => {
        patch(entry.id, { status: "uploading", progressPct: 5, error: undefined });
        try {
          const relativePath = await uploadFile(entry.file, entry.relativePath, entry.match, target, (pct) =>
            patch(entry.id, { progressPct: pct })
          );
          patch(entry.id, { status: "done", relativePath, progressPct: 100 });
        } catch (err) {
          patch(entry.id, { status: "error", error: err instanceof Error ? err.message : "Upload failed" });
        }
      });
      await invalidateMediaHomes(qc, true);
    } finally {
      unsubscribe();
      setUploading(false);
    }
  }

  return {
    queue,
    ready,
    blocked,
    uploading,
    add,
    uploadAll,
    identify: (id: string, match: IdentifyCandidateDto) => patch(id, { status: "identified", match }),
    allowUnidentified: (id: string, allow: boolean) => patch(id, { allowUnidentified: allow }),
    remove: (id: string) => {
      probes.remove(id);
      transfers.remove(id);
      setQueue(prev => prev.filter(entry => entry.id !== id));
    },
  };
}
