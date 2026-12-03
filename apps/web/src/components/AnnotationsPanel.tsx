import { useState } from "react";
import { Bookmark, Download, Highlighter, NotebookPen, Pencil, Trash2, X } from "lucide-react";
import type { AnnotationDto } from "@prism/api-client";
import { annotationsToMarkdown, locationLabel } from "@prism/player";
import { Button } from "@prism/ui";
import { downloadText, HIGHLIGHT_CSS, slugify, type AnnotationsApi } from "../lib/useAnnotations";

interface AnnotationsPanelProps {
  title: string;
  author: string | null | undefined;
  api: AnnotationsApi;
  onJump?: (a: AnnotationDto) => void;
  onClose?: () => void;
  /** Annotation whose note editor should open immediately (e.g. just created via "Add note"). */
  editId?: string | null;
  onEditDone?: () => void;
  className?: string;
}

const KIND_ICON = { highlight: Highlighter, bookmark: Bookmark, note: NotebookPen } as const;

/** Synced list of an item's highlights / bookmarks / notes with a Markdown note editor and export. */
export function AnnotationsPanel({ title, author, api, onJump, onClose, editId, onEditDone, className }: AnnotationsPanelProps) {
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const activeEdit = editing ?? editId ?? null;

  const startEdit = (a: AnnotationDto) => {
    setEditing(a.id);
    setDraft(a.note_markdown ?? "");
  };

  return (
    <aside
      className={`flex flex-col border-l border-zinc-800 bg-zinc-950 text-zinc-100 ${className ?? "w-80"}`}
      data-testid="annotations-panel"
      data-count={api.annotations.length}
    >
      <div className="flex items-center gap-1 px-3 h-11 border-b border-zinc-800 shrink-0">
        <span className="text-sm font-semibold flex-1">Notes & highlights</span>
        <Button
          size="icon"
          variant="ghost"
          title="Download Markdown"
          onClick={() => downloadText(`${slugify(title)}-annotations.md`, annotationsToMarkdown(title, author, api.annotations))}
          data-testid="annotations-export-md"
        >
          <Download className="h-4 w-4" />
        </Button>
        {onClose && (
          <Button size="icon" variant="ghost" onClick={onClose} data-testid="annotations-close">
            <X className="h-4 w-4" />
          </Button>
        )}
      </div>
      {api.error && <div className="px-3 py-1.5 text-xs text-amber-300">{api.error}</div>}
      <ul className="flex-1 overflow-y-auto divide-y divide-zinc-800/70">
        {api.annotations.length === 0 && (
          <li className="p-4 text-xs text-muted-foreground">
            Select text to highlight it, or add a bookmark. Everything syncs to your other devices.
          </li>
        )}
        {api.annotations.map((a) => {
          const Icon = KIND_ICON[a.kind];
          const loc = locationLabel(a.locator);
          const isEditing = activeEdit === a.id;
          return (
            <li
              key={a.id}
              className="p-3 space-y-1.5 text-sm"
              data-testid={`annotation-${a.id}`}
              data-kind={a.kind}
              data-note={a.note_markdown ?? ""}
            >
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <Icon className="h-3.5 w-3.5" />
                <span className="truncate flex-1">
                  {a.chapter_title ?? ""}
                  {loc ? ` · ${loc}` : ""}
                </span>
                {a.color && (
                  <span className="h-2.5 w-2.5 rounded-full" style={{ background: HIGHLIGHT_CSS[a.color] ?? a.color }} />
                )}
              </div>
              {a.selected_text && (
                <button
                  type="button"
                  className="block w-full text-left border-l-2 border-violet-500/70 pl-2 italic text-zinc-200 hover:text-white"
                  onClick={() => onJump?.(a)}
                  data-testid="annotation-jump"
                >
                  {a.selected_text}
                </button>
              )}
              {!a.selected_text && onJump && (
                <button type="button" className="text-xs text-violet-300 hover:underline" onClick={() => onJump(a)} data-testid="annotation-jump">
                  Go to {a.kind}
                </button>
              )}
              {isEditing ? (
                <div className="space-y-1.5">
                  <textarea
                    autoFocus
                    className="w-full min-h-24 rounded-md border border-zinc-700 bg-zinc-900 p-2 text-xs font-mono"
                    placeholder="Write a note (Markdown)…"
                    value={editing === a.id ? draft : (a.note_markdown ?? draft)}
                    onChange={(e) => {
                      if (editing !== a.id) setEditing(a.id);
                      setDraft(e.target.value);
                    }}
                    data-testid="annotation-note-input"
                  />
                  <div className="flex gap-1.5">
                    <Button
                      size="sm"
                      disabled={busy}
                      onClick={async () => {
                        setBusy(true);
                        try {
                          await api.update(a.id, { note_markdown: draft, kind: null, color: null });
                          setEditing(null);
                          onEditDone?.();
                        } finally {
                          setBusy(false);
                        }
                      }}
                      data-testid="annotation-note-save"
                    >
                      Save note
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        setEditing(null);
                        onEditDone?.();
                      }}
                    >
                      Cancel
                    </Button>
                  </div>
                </div>
              ) : (
                a.note_markdown && (
                  <p className="whitespace-pre-wrap text-xs text-zinc-300" data-testid="annotation-note">
                    {a.note_markdown}
                  </p>
                )
              )}
              {!isEditing && (
                <div className="flex gap-1">
                  <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={() => startEdit(a)} data-testid="annotation-edit">
                    <Pencil className="h-3 w-3 mr-1" /> {a.note_markdown ? "Edit note" : "Add note"}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="h-7 px-2 text-xs text-red-300"
                    onClick={() => void api.remove(a.id)}
                    data-testid="annotation-delete"
                  >
                    <Trash2 className="h-3 w-3 mr-1" /> Delete
                  </Button>
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </aside>
  );
}
