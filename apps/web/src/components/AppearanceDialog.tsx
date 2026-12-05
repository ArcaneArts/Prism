import { useRef, useState, type ReactNode } from "react";
import { Check, ImagePlus, Pipette, Trash2 } from "lucide-react";
import { Button, Dialog, Field, Input, cn, errorText } from "@prism/ui";
import { artUrl } from "../features/detail/parts";
import { prismClient } from "../lib/store";

/** Colors offered as swatches; any other comes from the picker. */
export const SWATCHES = ["#8b5cf6", "#3b82f6", "#06b6d4", "#22c55e", "#eab308", "#f97316", "#ef4444", "#ec4899"];

export interface Appearance {
  name: string;
  /** Stored picture (artifact id), or null for none. */
  picture: string | null;
  /** `#rrggbb`, or null to take the picture's color (or the app accent without one). */
  color: string | null;
}

/**
 * Edits a name, a picture and a color: a library's, a user's, or your own account's. `preview`
 * draws the picture as it will look (a rounded square, a circle).
 */
export function AppearanceDialog({
  title,
  nameLabel,
  initial,
  preview,
  onSave,
  onClose,
  extra,
}: {
  title: string;
  nameLabel: string;
  initial: Appearance;
  preview: (a: { src: string | null; color: string | null; name: string }) => ReactNode;
  onSave: (next: Appearance) => Promise<void>;
  onClose: () => void;
  /** More fields under the name (a library's content type). */
  extra?: ReactNode;
}) {
  const [name, setName] = useState(initial.name);
  const [picture, setPicture] = useState(initial.picture);
  const [color, setColor] = useState(initial.color);
  const [uploading, setUploading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const custom = color !== null && !SWATCHES.includes(color);

  const upload = async (file: File | undefined) => {
    if (!file) return;
    setUploading(true);
    setError(null);
    try {
      setPicture((await prismClient.uploadImage(file)).artifact_id);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setUploading(false);
    }
  };

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await onSave({ name: name.trim(), picture, color });
      onClose();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={title}
      onSubmit={() => void submit()}
      error={error}
      data-testid="appearance-dialog"
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy || uploading || !name.trim()} data-testid="appearance-save">
            {busy ? "Saving…" : "Save"}
          </Button>
        </>
      }
    >
      <div className="flex items-center gap-4">
        {preview({ src: artUrl(picture), color, name: name.trim() || initial.name })}
        <div className="flex flex-wrap gap-2">
          <Button type="button" size="sm" variant="outline" disabled={uploading} onClick={() => fileInput.current?.click()} data-testid="appearance-upload">
            <ImagePlus className="size-4" />
            {uploading ? "Uploading…" : picture ? "Change picture" : "Add picture"}
          </Button>
          {picture && (
            <Button type="button" size="sm" variant="ghost" onClick={() => setPicture(null)} data-testid="appearance-remove-picture">
              <Trash2 className="size-4" /> Remove
            </Button>
          )}
        </div>
        <input
          ref={fileInput}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          className="hidden"
          data-testid="appearance-file"
          onChange={(e) => {
            void upload(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
      </div>

      <Field label={nameLabel}>
        <Input value={name} onChange={(e) => setName(e.target.value)} required data-testid="appearance-name" />
      </Field>
      {extra}

      <Field label="Color" hint={color ? undefined : picture ? "From the picture" : "The app's accent"}>
        <div className="flex flex-wrap items-center gap-2" role="radiogroup" aria-label="Color">
          <Swatch label="Automatic" selected={color === null} onClick={() => setColor(null)} testid="appearance-color-auto">
            <span className="text-[10px] font-semibold text-muted-foreground">Auto</span>
          </Swatch>
          {SWATCHES.map((c) => (
            <Swatch key={c} label={c} color={c} selected={color === c} onClick={() => setColor(c)} testid={`appearance-color-${c.slice(1)}`} />
          ))}
          <label
            className={cn(
              "relative grid size-8 cursor-pointer place-items-center rounded-full ring-offset-2 ring-offset-zinc-950 transition",
              custom ? "ring-2 ring-foreground" : "ring-1 ring-wash/15 hover:ring-wash/40",
            )}
            style={{ background: custom ? color : "conic-gradient(#ef4444, #eab308, #22c55e, #06b6d4, #3b82f6, #8b5cf6, #ec4899, #ef4444)" }}
            title="Pick a color"
          >
            {custom ? <Check className="size-4 text-white drop-shadow" /> : <Pipette className="size-3.5 text-white drop-shadow" />}
            <input
              type="color"
              value={color ?? "#8b5cf6"}
              onChange={(e) => setColor(e.target.value.toLowerCase())}
              className="absolute inset-0 cursor-pointer opacity-0"
              aria-label="Pick a color"
              data-testid="appearance-color-custom"
            />
          </label>
        </div>
      </Field>
    </Dialog>
  );
}

function Swatch({
  label,
  color,
  selected,
  onClick,
  children,
  testid,
}: {
  label: string;
  color?: string;
  selected: boolean;
  onClick: () => void;
  children?: ReactNode;
  testid: string;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      aria-label={label}
      title={label}
      onClick={onClick}
      data-testid={testid}
      className={cn(
        "grid size-8 place-items-center rounded-full ring-offset-2 ring-offset-zinc-950 transition",
        selected ? "ring-2 ring-foreground" : "ring-1 ring-wash/15 hover:ring-wash/40",
        !color && "bg-muted",
      )}
      style={color ? { background: color } : undefined}
    >
      {children ?? (selected && <Check className="size-4 text-white drop-shadow" />)}
    </button>
  );
}
