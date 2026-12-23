import { useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, ImageUp, Lock } from "lucide-react";
import type { ArtworkCandidateDto, ArtworkSlot, MediaItemDetailDto, UpdateItemMetadataRequest } from "@prism/api-client";
import { ArtworkImage, Button, Dialog, Field, Input, Switch, Textarea, cn, errorText, toast } from "@prism/ui";
import { invalidateMediaHomes, queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { artUrl } from "../parts";
import { buildRequest, EditError, fieldsFor, hasBackdrop, initialValues, type FieldKey, type FieldSpec } from "./editFields";

/** A picture chosen for a slot: one of the catalogs' (fetched on save) or an upload (stored already). */
type Pick = { url: string; artifactId?: string; candidate?: string };

/**
 * Edit details: the kind's fields, a cover (and a backdrop for films and shows) from the item's
 * catalogs or an upload, and the lock that keeps rescans and online matching away. Saving locks the
 * item unless the switch is turned off.
 */
export function MetadataEditor({ detail, onClose }: { detail: MediaItemDetailDto; onClose: () => void }) {
  const qc = useQueryClient();
  const item = detail.summary;
  const kind = item.item_kind;
  const fields = fieldsFor(kind);
  const initial = useMemo(() => initialValues(detail), [detail]);
  const [values, setValues] = useState(initial);
  const [locked, setLocked] = useState(detail.metadata_locked || false);
  const [lockTouched, setLockTouched] = useState(false);
  const [picks, setPicks] = useState<Partial<Record<ArtworkSlot, Pick>>>({});
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const offered = useQuery({
    queryKey: ["item-artwork", item.id] as const,
    queryFn: () => prismClient.itemArtwork(item.id),
    staleTime: 60_000,
  });

  const changed = (next: Partial<Record<FieldKey, string>>) => {
    setValues((v) => ({ ...v, ...next }));
    // An edit is kept by locking, unless the switch was set by hand.
    if (!lockTouched) setLocked(true);
  };
  const choose = (slot: ArtworkSlot, pick: Pick) => {
    setPicks((p) => ({ ...p, [slot]: pick }));
    if (!lockTouched) setLocked(true);
  };

  async function save(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    let req: UpdateItemMetadataRequest;
    try {
      req = buildRequest(kind, initial, values);
    } catch (err) {
      setError(err instanceof EditError ? err.message : errorText(err));
      return;
    }
    setSaving(true);
    try {
      for (const slot of ["poster", "backdrop"] as const) {
        const pick = picks[slot];
        if (!pick) continue;
        const id = pick.artifactId ?? (await prismClient.fetchItemArtwork(item.id, pick.candidate!)).artifact_id;
        req[slot === "poster" ? "poster_artifact_id" : "backdrop_artifact_id"] = id;
      }
      if (Object.keys(req).length > 0 || locked !== detail.metadata_locked) req.locked = locked;
      if (Object.keys(req).length === 0) {
        onClose();
        return;
      }
      await prismClient.updateItemMetadata(item.id, req);
      await Promise.all([
        qc.invalidateQueries({ queryKey: queryKeys.itemDetail(item.id) }),
        qc.invalidateQueries({ queryKey: ["item-children"] }),
        invalidateMediaHomes(qc),
      ]);
      toast("Details saved", "info");
      onClose();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      dismissible={false}
      title="Edit details"
      onSubmit={save}
      error={error}
      errorTestId="metadata-editor-error"
      bodyClassName="space-y-6"
      data-testid="metadata-editor"
      footer={
        <>
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" disabled={saving} data-testid="metadata-editor-save">
            {saving ? "Saving…" : "Save"}
          </Button>
        </>
      }
    >
      <div className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-2">
        {fields.map((f) => (
          <FieldInput key={f.key} spec={f} value={values[f.key]} onChange={(v) => changed({ [f.key]: v })} />
        ))}
      </div>

      <ArtworkSection
        slot="poster"
        label={kind === "album" || kind === "track" || kind === "podcast_episode" ? "Cover" : "Poster"}
        current={artUrl(item.poster_artifact_id)}
        square={kind === "album" || kind === "track" || kind === "podcast_episode"}
        offered={offered.data?.filter((c) => c.slot === "poster")}
        loading={offered.isLoading}
        pick={picks.poster}
        onPick={(p) => choose("poster", p)}
        onError={setError}
      />
      {hasBackdrop(kind) && (
        <ArtworkSection
          slot="backdrop"
          label="Backdrop"
          current={artUrl(item.backdrop_artifact_id)}
          wide
          offered={offered.data?.filter((c) => c.slot === "backdrop")}
          loading={offered.isLoading}
          pick={picks.backdrop}
          onPick={(p) => choose("backdrop", p)}
          onError={setError}
        />
      )}

      <div className="flex items-start gap-3 rounded-lg bg-muted/40 p-3">
        <Lock className="mt-0.5 h-4 w-4 shrink-0 text-muted-foreground" />
        <Switch
          checked={locked}
          onChange={(e) => {
            setLocked(e.target.checked);
            setLockTouched(true);
          }}
          label="Keep these details"
          hint="Rescans and online matching leave a locked item alone."
          data-testid="metadata-editor-lock"
        />
      </div>
    </Dialog>
  );
}

function FieldInput({ spec, value, onChange }: { spec: FieldSpec; value: string; onChange: (v: string) => void }) {
  const testid = `edit-field-${spec.key}`;
  return (
    <Field label={spec.label} className={spec.half ? undefined : "sm:col-span-2"}>
      {spec.type === "long" ? (
        <Textarea rows={4} value={value} onChange={(e) => onChange(e.target.value)} data-testid={testid} />
      ) : (
        <Input
          value={value}
          inputMode={spec.type === "integer" ? "numeric" : spec.type === "decimal" ? "decimal" : undefined}
          onChange={(e) => onChange(e.target.value)}
          data-testid={testid}
        />
      )}
    </Field>
  );
}

function ArtworkSection({
  slot,
  label,
  current,
  square,
  wide,
  offered,
  loading,
  pick,
  onPick,
  onError,
}: {
  slot: ArtworkSlot;
  label: string;
  current: string | null;
  square?: boolean;
  wide?: boolean;
  offered?: ArtworkCandidateDto[];
  loading: boolean;
  pick?: Pick;
  onPick: (p: Pick) => void;
  onError: (message: string) => void;
}) {
  const file = useRef<HTMLInputElement>(null);
  const [uploading, setUploading] = useState(false);
  const shape = wide ? "aspect-video w-40" : square ? "aspect-square w-24" : "aspect-[2/3] w-24";
  const shown = pick?.url ?? current;

  async function upload(f: File) {
    setUploading(true);
    try {
      const { artifact_id } = await prismClient.uploadImage(f);
      onPick({ url: artUrl(artifact_id)!, artifactId: artifact_id });
    } catch (err) {
      onError(errorText(err));
    } finally {
      setUploading(false);
    }
  }

  return (
    <section className="space-y-2" data-testid={`artwork-${slot}`}>
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-sm font-medium">{label}</h3>
        <Button type="button" size="sm" variant="outline" disabled={uploading} onClick={() => file.current?.click()} data-testid={`artwork-upload-${slot}`}>
          <ImageUp className="h-3.5 w-3.5" /> {uploading ? "Uploading…" : "Upload"}
        </Button>
        <input
          ref={file}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          className="hidden"
          data-testid={`artwork-file-${slot}`}
          onChange={(e) => {
            const f = e.target.files?.[0];
            e.target.value = "";
            if (f) void upload(f);
          }}
        />
      </div>
      <div className="flex gap-2 overflow-x-auto pb-1">
        <Thumb url={shown} shape={shape} label={pick ? "Chosen" : "Current"} selected />
        {offered?.map((c) => (
          <Thumb
            key={c.url}
            url={c.url}
            shape={shape}
            label={c.source}
            selected={pick?.candidate === c.url}
            onClick={() => onPick({ url: c.url, candidate: c.url })}
            testid={`artwork-option-${slot}`}
          />
        ))}
      </div>
      {!loading && offered && offered.length === 0 && (
        <p className="text-xs text-muted-foreground">The catalogs this item matched offer no other pictures. You can upload one.</p>
      )}
    </section>
  );
}

function Thumb({
  url,
  shape,
  label,
  selected,
  onClick,
  testid,
}: {
  url: string | null;
  shape: string;
  label: string;
  selected?: boolean;
  onClick?: () => void;
  testid?: string;
}) {
  const body = (
    <>
      <span className={cn("relative block overflow-hidden rounded-md bg-muted", shape, selected && onClick && "ring-2 ring-primary")}>
        {url ? <ArtworkImage src={url} alt="" loading="lazy" className="h-full w-full object-cover" /> : null}
        {selected && onClick && (
          <span className="absolute right-1 top-1 rounded-full bg-primary p-0.5 text-primary-foreground">
            <Check className="h-3 w-3" />
          </span>
        )}
      </span>
      <span className="mt-1 block truncate text-[11px] text-muted-foreground">{label}</span>
    </>
  );
  return onClick ? (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={Boolean(selected)}
      className="shrink-0 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      data-testid={testid}
    >
      {body}
    </button>
  ) : (
    <div className="shrink-0">{body}</div>
  );
}
