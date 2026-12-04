import { NotebookPen } from "lucide-react";
import { HIGHLIGHT_COLORS, HIGHLIGHT_CSS, type HighlightColor } from "../../../lib/useAnnotations";

interface SelectionToolbarProps {
  x: number;
  y: number;
  testIdPrefix: string;
  onHighlight: (color: HighlightColor) => void;
  onNote: () => void;
}

/** Floating "highlight / add note" bar shown over a text selection. */
export function SelectionToolbar({ x, y, testIdPrefix, onHighlight, onNote }: SelectionToolbarProps) {
  return (
    <div
      className="prism-pop-in fixed z-[60] flex items-center gap-1 rounded-full bg-secondary px-2 py-1 shadow-xl"
      style={{ left: Math.max(8, x - 90), top: Math.max(56, y - 46) }}
      // Keep the text selection alive while clicking the toolbar.
      onMouseDown={(e) => e.preventDefault()}
      data-testid={`${testIdPrefix}-selection-toolbar`}
    >
      {HIGHLIGHT_COLORS.map((c) => (
        <button
          key={c}
          type="button"
          title={`Highlight ${c}`}
          aria-label={`Highlight ${c}`}
          className="h-6 w-6 rounded-full ring-1 ring-white/20 transition hover:scale-110 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          style={{ background: HIGHLIGHT_CSS[c] }}
          onClick={() => onHighlight(c)}
          data-testid={`${testIdPrefix}-highlight-color-${c}`}
        />
      ))}
      <button
        type="button"
        className="ml-1 flex items-center gap-1 rounded-full px-2 py-1 text-xs text-foreground hover:bg-white/[0.06]"
        onClick={onNote}
        data-testid={`${testIdPrefix}-add-note-btn`}
      >
        <NotebookPen className="h-3.5 w-3.5" /> Note
      </button>
    </div>
  );
}
