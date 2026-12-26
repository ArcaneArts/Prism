import { useRef, useState, type ChangeEvent } from "react";
import { AlertTriangle, FilePlus2, FolderUp, RefreshCw, Upload } from "lucide-react";
import { ActionButton, Card, CardContent, EmptyState, Field, List, SectionHeader, Select } from "@prism/ui";
import { canEncrypt } from "../../../lib/localCrypto";
import { useLibraries, useUploadTargets } from "../../../lib/queries";
import { IdentifyDialog } from "../identify/IdentifyDialog";
import { inferIdentifyKind, queryFromFilename } from "../identify/kinds";
import { UploadRow } from "./UploadRow";
import { useUploadQueue, type StagedFile } from "./useUploadQueue";

export function UploadSection() {
  const libraryQuery = useLibraries();
  const targetQuery = useUploadTargets();
  const [resolving, setResolving] = useState<StagedFile | null>(null);
  const [dragging, setDragging] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);
  const folderInput = useRef<HTMLInputElement>(null);
  const q = useUploadQueue();
  const { choice, setChoice } = q;

  const loading = libraryQuery.isPending || targetQuery.isPending;
  const failed = libraryQuery.isError || targetQuery.isError;
  const targets = failed ? [] : targetQuery.data ?? [];
  const libraries = (libraryQuery.data ?? []).flatMap((entry) => {
    const options = targets.filter((target) => target.library_id === entry.id);
    const preferred = options.find((target) => target.source_id === entry.default_upload_source_id) ?? options[0];
    return preferred ? [{ ...entry, options, preferred }] : [];
  });
  const library = choice ? libraries.find((entry) => entry.id === choice.library_id) : libraries[0];
  const sources = library?.options ?? [];
  const target = choice ? sources.find((entry) => entry.source_id === choice.source_id) : library?.preferred;
  const count = q.ready.length;
  const busy = q.uploading || q.collecting;
  const disabled = !target || busy;
  const needsSecurePage = Boolean(target?.encrypt_s3) && !canEncrypt();

  function addFiles(event: ChangeEvent<HTMLInputElement>) {
    const input = event.currentTarget;
    // A destination refresh while the chooser is open must not lose the selection.
    if (target) setChoice(target);
    void q.add(input.files);
    input.value = "";
  }

  return (
    <section
      className="space-y-4 data-[dragging=true]:rounded-lg data-[dragging=true]:ring-2 data-[dragging=true]:ring-primary"
      data-testid="import-all-tab"
      data-dragging={dragging}
      onDragOver={event => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = disabled ? "none" : "copy";
        setDragging(!disabled);
      }}
      onDragLeave={event => {
        if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDragging(false);
      }}
      onDrop={event => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        setDragging(false);
        if (disabled) return;
        setChoice(target);
        void q.add(event.dataTransfer);
      }}
    >
      <SectionHeader
        title="Upload"
        action={
          <div className="flex items-center gap-1.5">
            <ActionButton
              icon={FilePlus2}
              label="Add files"
              variant="outline"
              disabled={disabled}
              onClick={() => fileInput.current?.click()}
            />
            <ActionButton
              icon={FolderUp}
              label="Add folder"
              variant="outline"
              disabled={disabled}
              onClick={() => folderInput.current?.click()}
            />
            <ActionButton
              icon={Upload}
              label={q.paused ? "Paused" : q.uploading ? "Uploading…" : `Upload ${count} file${count === 1 ? "" : "s"}`}
              disabled={disabled || needsSecurePage || count === 0}
              onClick={() => target && void q.uploadAll(target)}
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
        disabled={disabled}
        onChange={addFiles}
      />
      <input
        ref={folderInput}
        type="file"
        webkitdirectory=""
        multiple
        className="hidden"
        data-testid="import-folder-input"
        disabled={disabled}
        onChange={addFiles}
      />

      {loading ? (
        <p role="status" className="text-sm text-muted-foreground">Loading upload destinations…</p>
      ) : failed || libraries.length === 0 ? (
        <EmptyState
          icon={failed ? AlertTriangle : FolderUp}
          title={failed ? "Couldn't load upload destinations" : "No upload destinations"}
          testid={failed ? "import-destination-error" : "import-no-destination"}
          action={
            <ActionButton
              icon={RefreshCw}
              label="Try again"
              variant="outline"
              onClick={() => void Promise.all([libraryQuery.refetch(), targetQuery.refetch()])}
            />
          }
        >
          {!failed && "An admin can grant Manage access and enable uploads on a writable source."}
        </EmptyState>
      ) : (
        <Card>
          <CardContent className="grid grid-cols-1 gap-3 pt-6 md:grid-cols-2">
            <Field label="Library">
              <Select
                value={library?.id ?? ""}
                disabled={busy}
                onChange={(event) => setChoice(libraries.find((entry) => entry.id === event.target.value)?.preferred)}
                data-testid="import-library-select"
              >
                {!library && <option value="" disabled>Choose a library</option>}
                {libraries.map((entry) => (
                  <option key={entry.id} value={entry.id}>{entry.name} ({entry.content_type})</option>
                ))}
              </Select>
            </Field>
            <Field label="Source">
              <Select
                value={target?.source_id ?? ""}
                disabled={!library || busy}
                onChange={(event) => setChoice(sources.find((entry) => entry.source_id === event.target.value))}
                data-testid="import-source-select"
              >
                {!target && <option value="" disabled>Choose a source</option>}
                {sources.map((entry) => (
                  <option key={entry.source_id} value={entry.source_id}>
                    {entry.name} ({entry.driver_kind === "s3" ? entry.encrypt_s3 ? "Encrypted S3" : "S3" : "Folder"})
                  </option>
                ))}
              </Select>
            </Field>
            {!target && <p role="alert" className="text-sm md:col-span-2">This destination is no longer available. Choose another.</p>}
            {needsSecurePage && (
              <p role="alert" className="text-sm md:col-span-2">
                Your browser encrypts files for this source before it sends them. That needs HTTPS or the desktop app.
              </p>
            )}
          </CardContent>
        </Card>
      )}

      {q.blocked.length > 0 && (
        <div
          className="flex items-start gap-3 rounded-lg bg-warn-box p-4 text-sm text-foreground"
          data-testid="unidentified-warning-banner"
        >
          <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-amber-400" />
          <div>
            <div className="font-semibold">
              {q.blocked.length} unidentified file{q.blocked.length === 1 ? "" : "s"} won't upload
            </div>
            <p className="mt-0.5 text-xs">Identify them, or tick "Upload anyway".</p>
          </div>
        </div>
      )}

      {q.collecting && <p role="status" className="text-sm text-muted-foreground">Reading folder…</p>}
      {q.selectionError && <p role="alert" className="text-sm">{q.selectionError}</p>}
      {q.queue.length === 0 && target && !q.collecting && (
        <EmptyState icon={FolderUp} title="No files added" className="py-8">
          Drop files or folders here to review them before uploading.
        </EmptyState>
      )}
      {q.queue.length > 0 && (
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
