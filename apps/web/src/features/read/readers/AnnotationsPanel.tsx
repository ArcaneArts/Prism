import { useState, type ReactNode } from "react";
import { Bookmark, Download, Highlighter, NotebookPen, Pencil, Trash2, X } from "lucide-react";
import type { AnnotationDto } from "@prism/api-client";
import { annotationsToMarkdown, locationLabel } from "@prism/player";
import { Button, IconButton, cn } from "@prism/ui";
import { downloadText, HIGHLIGHT_CSS, slugify, type AnnotationsApi } from "../../../lib/useAnnotations";

interface AnnotationsPanelProps {
  title: string;
  author: string | null | undefined;
  api: AnnotationsApi;
  onJump?: (a: AnnotationDto) => void;
  onClose?: () => void;
  /** Annotation whose note editor should open immediately (e.g. just created via "Add note"). */
  editId?: string | null;
  onEditDone?: () => void;
  /** Panel heading. Defaults to "Notes & highlights". */
  heading?: string;
  /** Extra header control, e.g. the audio player's "Bookmark" button. */
  action?: ReactNode;
  emptyText?: string;
  className?: string;
}

const KIND_ICON = { highlight: Highlighter, bookmark: Bookmark, note: NotebookPen } as const;

/**
 * Synced list of an item's highlights / bookmarks / notes with a Markdown note editor and export.
 * Each annotation is a flat tile: no card or divider, a hover layer, and its actions inline.
 */
export function AnnotationsPanel({
  title,
  author,
  api,
  onJump,
  onClose,
  editId,
  onEditDone,
  heading = "Notes & highlights",
  action,
  emptyText = "Select text to highlight it.",
  className,
}: AnnotationsPanelProps) {
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const activeEdit = editing ?? editId ?? null;

  return (
    <aside
      className={cn("flex flex-col bg-card text-card-foreground", className ?? "w-80")}
      data-testid="annotations-panel"
      data-count={api.annotations.length}
    >
      <div className="flex h-11 shrink-0 items-center gap-1 px-3">
        <span className="flex-1 text-sm font-semibold">{heading}</span>
        {action}
        <IconButton
          icon={Download}
          label="Download Markdown"
          onClick={() => downloadText(`${slugify(title)}-annotations.md`, annotationsToMarkdown(title, author, api.annotations))}
          data-testid="annotations-export-md"
        />
        {onClose && <IconButton icon={X} label="Close" onClick={onClose} data-testid="annotations-close" />}
      </div>
      {api.error && <div className="px-3 py-1.5 text-xs text-destructive">{api.error}</div>}
      <ul className="flex-1 space-y-0.5 overflow-y-auto p-1">
        {api.annotations.length === 0 && <li className="p-3 text-xs text-muted-foreground">{emptyText}</li>}
        {api.annotations.map((a) => (
          <AnnotationTile
            key={a.id}
            a={a}
            editing={activeEdit === a.id}
            draft={editing === a.id ? draft : (a.note_markdown ?? draft)}
            onDraft={(text) => {
              if (editing !== a.id) setEditing(a.id);
              setDraft(text);
            }}
            onEdit={() => {
              setEditing(a.id);
              setDraft(a.note_markdown ?? "");
            }}
            onSave={async () => {
              await api.update(a.id, { note_markdown: draft, kind: null, color: null });
              setEditing(null);
              onEditDone?.();
            }}
            onCancel={() => {
              setEditing(null);
              onEditDone?.();
            }}
            onDelete={() => void api.remove(a.id)}
            onJump={onJump}
          />
        ))}
      </ul>
    </aside>
  );
}

function AnnotationTile({
  a,
  editing,
  draft,
  onDraft,
  onEdit,
  onSave,
  onCancel,
  onDelete,
  onJump,
}: {
  a: AnnotationDto;
  editing: boolean;
  draft: string;
  onDraft: (text: string) => void;
  onEdit: () => void;
  onSave: () => Promise<void>;
  onCancel: () => void;
  onDelete: () => void;
  onJump?: (a: AnnotationDto) => void;
}) {
  const [busy, setBusy] = useState(false);
  const Icon = KIND_ICON[a.kind];
  const loc = locationLabel(a.locator);
  return (
    <li
      className="space-y-1.5 rounded-lg px-3 py-2.5 text-sm transition-colors hover:bg-wash/[0.04]"
      data-testid={`annotation-${a.id}`}
      data-kind={a.kind}
      data-note={a.note_markdown ?? ""}
    >
      <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <Icon className="h-3.5 w-3.5" />
        <span className="flex-1 truncate">
          {a.chapter_title ?? ""}
          {loc ? ` · ${loc}` : ""}
        </span>
        {a.color && <span className="h-2.5 w-2.5 rounded-full" style={{ background: HIGHLIGHT_CSS[a.color] ?? a.color }} />}
      </div>
      {a.selected_text && (
        <button
          type="button"
          className="block w-full rounded border-l-2 border-tint-500 pl-2 text-left italic text-secondary-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          onClick={() => onJump?.(a)}
          data-testid="annotation-jump"
        >
          {a.selected_text}
        </button>
      )}
      {!a.selected_text && onJump && (
        <button type="button" className="text-xs text-tint-300 hover:underline" onClick={() => onJump(a)} data-testid="annotation-jump">
          Go to {a.kind}
        </button>
      )}
      {editing ? (
        <div className="space-y-1.5">
          <textarea
            autoFocus
            className="min-h-24 w-full rounded-md border border-input bg-background p-2 font-mono text-base md:text-xs"
            placeholder="Write a note (Markdown)…"
            value={draft}
            onChange={(e) => onDraft(e.target.value)}
            data-testid="annotation-note-input"
          />
          <div className="flex gap-1.5">
            <Button
              size="sm"
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                try {
                  await onSave();
                } finally {
                  setBusy(false);
                }
              }}
              data-testid="annotation-note-save"
            >
              Save note
            </Button>
            <Button size="sm" variant="ghost" onClick={onCancel}>
              Cancel
            </Button>
          </div>
        </div>
      ) : (
        a.note_markdown && (
          <p className="select-text whitespace-pre-wrap text-xs text-secondary-foreground" data-testid="annotation-note">
            {a.note_markdown}
          </p>
        )
      )}
      {!editing && (
        <div className="-ml-2 flex gap-1">
          <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={onEdit} data-testid="annotation-edit">
            <Pencil className="mr-1 h-3 w-3" /> {a.note_markdown ? "Edit note" : "Add note"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2 text-xs text-muted-foreground hover:text-destructive"
            onClick={onDelete}
            data-testid="annotation-delete"
          >
            <Trash2 className="mr-1 h-3 w-3" /> Delete
          </Button>
        </div>
      )}
    </li>
  );
}
