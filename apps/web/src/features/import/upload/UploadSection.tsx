import { useRef, useState } from "react";
import { AlertTriangle, FolderUp, Upload } from "lucide-react";
import { ActionButton, Card, CardContent, EmptyState, Field, List, SectionHeader, Select } from "@prism/ui";
import { useLibraries, useSources } from "../../../lib/queries";
import { IdentifyDialog } from "../identify/IdentifyDialog";
import { inferIdentifyKind, queryFromFilename } from "../identify/kinds";
import { UploadRow } from "./UploadRow";
import { useUploadQueue, type StagedFile } from "./useUploadQueue";

export function UploadSection() {
  const libraries = useLibraries().data ?? [];
  const writable = (useSources().data ?? []).filter((s) => s.access_mode === "read_write");
  const [libraryId, setLibraryId] = useState("");
  const [sourceId, setSourceId] = useState("");
  const [resolving, setResolving] = useState<StagedFile | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const q = useUploadQueue();

  const target = { libraryId: libraryId || libraries[0]?.id || "", sourceId: sourceId || writable[0]?.id || "" };
  const count = q.ready.length;

  return (
    <section className="space-y-4" data-testid="import-all-tab">
      <SectionHeader
        title="Upload"
        action={
          <div className="flex items-center gap-1.5">
            <ActionButton icon={FolderUp} label="Add files" variant="outline" onClick={() => fileInput.current?.click()} />
            <ActionButton
              icon={Upload}
              label={q.uploading ? "Uploading…" : `Upload ${count} file${count === 1 ? "" : "s"}`}
              disabled={q.uploading || count === 0 || !target.sourceId}
              onClick={() => void q.uploadAll(target)}
              data-testid="start-import-upload-btn"
            />
          </div>
        }
      />
      <input
        ref={fileInput}
        type="file"
        multiple
        className="hidden"
        data-testid="import-file-input"
        onChange={(e) => {
          void q.add(e.target.files);
          e.target.value = "";
        }}
      />

      <Card>
        <CardContent className="grid grid-cols-1 gap-3 pt-6 md:grid-cols-2">
          <Field label="Library">
            <Select value={target.libraryId} onChange={(e) => setLibraryId(e.target.value)} data-testid="import-library-select">
              {libraries.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name} ({l.content_type})
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Source">
            <Select value={target.sourceId} onChange={(e) => setSourceId(e.target.value)} data-testid="import-source-select">
              {writable.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name} ({s.driver_kind === "s3" && s.encrypt_s3 ? "Encrypted S3" : s.driver_kind})
                </option>
              ))}
            </Select>
          </Field>
        </CardContent>
      </Card>

      {q.blocked.length > 0 && (
        <div
          className="flex items-start gap-3 rounded-lg bg-amber-950/40 p-4 text-sm text-amber-200"
          data-testid="unidentified-warning-banner"
        >
          <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-amber-400" />
          <div>
            <div className="font-semibold">
              {q.blocked.length} unidentified file{q.blocked.length === 1 ? "" : "s"} won't upload
            </div>
            <p className="mt-0.5 text-xs text-amber-300/80">Identify them, or tick "Upload anyway".</p>
          </div>
        </div>
      )}

      {q.queue.length === 0 ? (
        <EmptyState icon={FolderUp} title="No files added" className="py-8" />
      ) : (
        <List>
          {q.queue.map((item) => (
            <UploadRow
              key={item.id}
              item={item}
              onIdentify={() => setResolving(item)}
              onAllow={(allow) => q.allowUnidentified(item.id, allow)}
              onRemove={() => q.remove(item.id)}
            />
          ))}
        </List>
      )}

      {resolving && (
        <IdentifyDialog
          filename={resolving.file.name}
          initialKind={inferIdentifyKind(resolving.file.name)}
          initialQuery={queryFromFilename(resolving.file.name)}
          onSelect={(cand) => {
            q.identify(resolving.id, cand);
            setResolving(null);
          }}
          onClose={() => setResolving(null)}
        />
      )}
    </section>
  );
}
