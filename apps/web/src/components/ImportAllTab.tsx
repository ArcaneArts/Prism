import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  FolderUp,
  Search,
  ShieldCheck,
  Trash2,
  Upload,
} from "lucide-react";
import type { IdentifyCandidateDto } from "@prism/api-client";
import { encryptAllWebCrypto } from "@prism/player";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle } from "@prism/ui";
import { prismClient } from "../lib/store";
import { IdentifyModal, inferIdentifyKindFromFilename } from "./IdentifyModal";

interface StagedImportFile {
  id: string;
  file: File;
  relativePath: string;
  status: "probing" | "identified" | "unidentified" | "uploading" | "done" | "error";
  match: IdentifyCandidateDto | null;
  allowUnidentified: boolean;
  progressPct: number;
  error?: string;
}

export function ImportAllTab() {
  const qc = useQueryClient();
  const [selectedLibraryId, setSelectedLibraryId] = useState<string>("");
  const [selectedSourceId, setSelectedSourceId] = useState<string>("");
  const [queue, setQueue] = useState<StagedImportFile[]>([]);
  const [resolvingEntry, setResolvingEntry] = useState<StagedImportFile | null>(null);
  const [uploading, setUploading] = useState(false);

  const libsQuery = useQuery({
    queryKey: ["libraries"],
    queryFn: () => prismClient.getLibraries(),
  });
  const sourcesQuery = useQuery({
    queryKey: ["admin-sources"],
    queryFn: () => prismClient.listSources(),
  });

  const writableSources = (sourcesQuery.data ?? []).filter(
    (s) => s.access_mode === "read_write"
  );
  const effectiveLibId = selectedLibraryId || libsQuery.data?.[0]?.id || "";
  const effectiveSourceId = selectedSourceId || writableSources[0]?.id || "";

  async function handleFilesSelected(fileList: FileList | null) {
    if (!fileList || fileList.length === 0) return;
    const files = Array.from(fileList);
    const staged: StagedImportFile[] = files.map((file, idx) => ({
      id: `${Date.now()}-${idx}-${file.name}`,
      file,
      relativePath: (file.webkitRelativePath || file.name).replace(/^\/+/, ""),
      status: "probing",
      match: null,
      allowUnidentified: false,
      progressPct: 0,
    }));
    setQueue((prev) => [...prev, ...staged]);

    // Pre-upload identification BEFORE uploading a single byte!
    await Promise.all(
      staged.map(async (entry) => {
        try {
          const probe = await prismClient.identifyProbe({
            filename: entry.file.name,
            relative_path: entry.relativePath,
            size_bytes: entry.file.size,
            opensubtitles_hash: null,
            hint_kind: null,
          });
          setQueue((prev) =>
            prev.map((q) =>
              q.id === entry.id
                ? {
                    ...q,
                    status: probe.confident_match ? "identified" : "unidentified",
                    match: probe.confident_match ?? null,
                  }
                : q
            )
          );
        } catch {
          setQueue((prev) =>
            prev.map((q) => (q.id === entry.id ? { ...q, status: "unidentified" } : q))
          );
        }
      })
    );
  }

  const readyToUpload = queue.filter(
    (q) => q.status === "identified" || (q.status === "unidentified" && q.allowUnidentified)
  );
  const blockedUnidentified = queue.filter(
    (q) => q.status === "unidentified" && !q.allowUnidentified
  );

  async function uploadSingle(entry: StagedImportFile) {
    setQueue((prev) =>
      prev.map((q) =>
        q.id === entry.id ? { ...q, status: "uploading", progressPct: 5, error: undefined } : q
      )
    );
    try {
      const preId = entry.match
        ? {
            provider: entry.match.provider,
            external_id: entry.match.external_id,
            item_kind: entry.match.item_kind,
            title: entry.match.title,
            year: entry.match.year,
            season_number: entry.match.season_number,
            episode_number: entry.match.episode_number,
          }
        : null;

      const sess = await prismClient.createUpload({
        target_library_id: effectiveLibId || null,
        target_source_id: effectiveSourceId,
        relative_path: entry.relativePath,
        plaintext_size_bytes: entry.file.size,
        chunk_size_bytes: null,
        conflict_policy: "rename",
        pre_identified: preId,
      });

      const plainBytes = new Uint8Array(await entry.file.arrayBuffer());
      const payloadBytes = sess.encryption
        ? await encryptAllWebCrypto(
            sess.encryption.file_key_b64,
            sess.encryption.file_salt_b64,
            sess.encryption.chunk_size_bytes,
            plainBytes
          )
        : plainBytes;

      setQueue((prev) =>
        prev.map((q) => (q.id === entry.id ? { ...q, progressPct: 35 } : q))
      );

      const partReceipts: { part_number: number; etag: string }[] = [];
      const partSize = Math.max(sess.chunk_size_bytes, 5 * 1024 * 1024);
      const totalParts = Math.max(1, Math.ceil(payloadBytes.length / partSize));

      for (let i = 0; i < totalParts; i++) {
        const start = i * partSize;
        const end = Math.min(payloadBytes.length, start + partSize);
        const slice = payloadBytes.slice(start, end);
        const partNumber = i + 1;

        if (sess.direct_s3_multipart) {
          const presign = await prismClient.presignUploadPart(sess.upload_id, partNumber);
          const putRes = await fetch(presign.url, { method: "PUT", body: slice });
          if (!putRes.ok) {
            throw new Error(`Direct S3 part ${partNumber} failed (${putRes.status})`);
          }
          const etag = (putRes.headers.get("etag") ?? "").replaceAll('"', "");
          partReceipts.push({ part_number: partNumber, etag });
        } else {
          const res = await prismClient.patchUploadChunk(sess.upload_id, start, slice);
          partReceipts.push({ part_number: partNumber, etag: res.etag });
        }

        const pct = 35 + Math.round(((i + 1) / totalParts) * 55);
        setQueue((prev) =>
          prev.map((q) => (q.id === entry.id ? { ...q, progressPct: pct } : q))
        );
      }

      await prismClient.completeUpload(sess.upload_id, {
        parts: partReceipts,
        expected_blake3: null,
      });

      setQueue((prev) =>
        prev.map((q) =>
          q.id === entry.id ? { ...q, status: "done", progressPct: 100 } : q
        )
      );
    } catch (err) {
      setQueue((prev) =>
        prev.map((q) =>
          q.id === entry.id
            ? {
                ...q,
                status: "error",
                error: err instanceof Error ? err.message : "Upload failed",
              }
            : q
        )
      );
    }
  }

  async function handleStartUploads() {
    if (!effectiveSourceId || readyToUpload.length === 0) return;
    setUploading(true);
    try {
      await Promise.all(readyToUpload.map((item) => uploadSingle(item)));
      await qc.invalidateQueries({ queryKey: ["watch-home"] });
      await qc.invalidateQueries({ queryKey: ["listen-home"] });
      await qc.invalidateQueries({ queryKey: ["read-home"] });
      await qc.invalidateQueries({ queryKey: ["pending"] });
    } finally {
      setUploading(false);
    }
  }

  return (
    <div className="space-y-6" data-testid="import-all-tab">
      <div>
        <h1 className="text-xl font-bold">Import All — Identify Before Upload</h1>
        <p className="text-xs text-muted-foreground">
          Prism identifies your files locally before uploading a single byte. Unidentified files are
          held for review, and S3 destinations automatically encrypt each file with a unique
          AES-256-GCM key.
        </p>
      </div>

      <Card>
        <CardHeader>
          <CardTitle className="text-sm">1. Destination & Files</CardTitle>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
            <div className="space-y-1">
              <label className="text-xs text-muted-foreground">Target Library</label>
              <select
                className="w-full h-9 rounded-md border border-input bg-background px-3 text-sm"
                value={effectiveLibId}
                onChange={(e) => setSelectedLibraryId(e.target.value)}
                data-testid="import-library-select"
              >
                {libsQuery.data?.map((l) => (
                  <option key={l.id} value={l.id}>
                    {l.name} ({l.content_type})
                  </option>
                ))}
              </select>
            </div>
            <div className="space-y-1">
              <label className="text-xs text-muted-foreground">Destination Source</label>
              <select
                className="w-full h-9 rounded-md border border-input bg-background px-3 text-sm"
                value={effectiveSourceId}
                onChange={(e) => setSelectedSourceId(e.target.value)}
                data-testid="import-source-select"
              >
                {writableSources.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name} ({s.driver_kind === "s3" && s.encrypt_s3 ? "Encrypted S3" : s.driver_kind})
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="flex flex-wrap gap-3">
            <label className="inline-flex items-center gap-2 rounded-md border border-dashed border-zinc-700 bg-zinc-900/50 px-4 py-2.5 text-sm cursor-pointer hover:border-primary">
              <FolderUp className="h-4 w-4 text-primary" />
              <span>Select Media Files</span>
              <input
                type="file"
                multiple
                className="hidden"
                data-testid="import-file-input"
                onChange={(e) => void handleFilesSelected(e.target.files)}
              />
            </label>

            <Button
              disabled={uploading || readyToUpload.length === 0 || !effectiveSourceId}
              onClick={handleStartUploads}
              data-testid="start-import-upload-btn"
            >
              <Upload className="h-4 w-4" />
              {uploading
                ? "Encrypting & Uploading..."
                : `Upload ${readyToUpload.length} Ready File(s)`}
            </Button>
          </div>
        </CardContent>
      </Card>

      {blockedUnidentified.length > 0 && (
        <div
          className="rounded-lg border border-amber-800 bg-amber-950/40 p-4 flex items-start gap-3 text-sm text-amber-200"
          data-testid="unidentified-warning-banner"
        >
          <AlertTriangle className="h-5 w-5 text-amber-400 shrink-0 mt-0.5" />
          <div>
            <div className="font-semibold">
              {blockedUnidentified.length} file(s) could not be automatically identified
            </div>
            <p className="text-xs text-amber-300/80 mt-0.5">
              They will NOT be uploaded until you identify them via Search Metadata (or explicitly
              confirm uploading unidentified).
            </p>
          </div>
        </div>
      )}

      {queue.length > 0 && (
        <div className="space-y-2">
          {queue.map((item) => (
            <Card
              key={item.id}
              className="p-3.5 flex flex-wrap items-center justify-between gap-3"
              data-testid={`import-row-${item.file.name}`}
            >
              <div className="flex items-center gap-3 min-w-0">
                {item.match?.poster_url ? (
                  <img
                    src={item.match.poster_url}
                    alt={item.match.title}
                    className="h-12 w-8 rounded object-cover shrink-0"
                  />
                ) : (
                  <div className="h-12 w-8 rounded bg-zinc-900 flex items-center justify-center shrink-0">
                    <ShieldCheck className="h-4 w-4 text-zinc-600" />
                  </div>
                )}
                <div className="min-w-0">
                  <div className="font-medium text-sm truncate">
                    {item.match ? `${item.match.title}${item.match.year ? ` (${item.match.year})` : ""}` : item.file.name}
                  </div>
                  <div className="text-xs text-muted-foreground truncate">
                    {item.relativePath} · {(item.file.size / 1024).toFixed(1)} KB
                  </div>
                  {item.error && <div className="text-xs text-red-400">{item.error}</div>}
                </div>
              </div>

              <div className="flex items-center gap-2">
                {item.status === "identified" && (
                  <Badge variant="success">
                    <CheckCircle2 className="h-3 w-3 mr-1" /> Ready
                  </Badge>
                )}
                {item.status === "unidentified" && (
                  <>
                    <Badge variant="warning">Unidentified</Badge>
                    <Button
                      size="sm"
                      onClick={() => setResolvingEntry(item)}
                      data-testid={`import-resolve-${item.file.name}`}
                    >
                      <Search className="h-3.5 w-3.5" /> Identify
                    </Button>
                    <label className="text-xs flex items-center gap-1 text-muted-foreground">
                      <input
                        type="checkbox"
                        checked={item.allowUnidentified}
                        onChange={(e) =>
                          setQueue((prev) =>
                            prev.map((q) =>
                              q.id === item.id
                                ? { ...q, allowUnidentified: e.target.checked }
                                : q
                            )
                          )
                        }
                      />
                      Upload anyway
                    </label>
                  </>
                )}
                {item.status === "uploading" && (
                  <Badge variant="default">Uploading {item.progressPct}%</Badge>
                )}
                {item.status === "done" && (
                  <Badge variant="success" data-testid={`import-done-${item.file.name}`}>
                    Uploaded & Cataloged
                  </Badge>
                )}
                {item.status === "probing" && <Badge variant="secondary">Identifying...</Badge>}
                <Button
                  size="icon"
                  variant="ghost"
                  onClick={() => setQueue((prev) => prev.filter((q) => q.id !== item.id))}
                >
                  <Trash2 className="h-4 w-4" />
                </Button>
              </div>
            </Card>
          ))}
        </div>
      )}

      {resolvingEntry && (
        <IdentifyModal
          filename={resolvingEntry.file.name}
          initialKind={inferIdentifyKindFromFilename(resolvingEntry.file.name)}
          onSelect={(cand) => {
            setQueue((prev) =>
              prev.map((q) =>
                q.id === resolvingEntry.id ? { ...q, status: "identified", match: cand } : q
              )
            );
            setResolvingEntry(null);
          }}
          onClose={() => setResolvingEntry(null)}
        />
      )}
    </div>
  );
}
