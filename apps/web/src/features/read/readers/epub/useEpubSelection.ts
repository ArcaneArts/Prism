import { useCallback, useState } from "react";
import { cfiRangeFromSelection, type CfiNode } from "@prism/player";

export interface EpubSelection {
  cfi: string;
  text: string;
  chapterTitle: string;
  /** Viewport point above the selection, where the toolbar goes. */
  x: number;
  y: number;
}

/**
 * Turns the window's text selection into a CFI range, when it starts and ends inside the same
 * rendered chapter (`article[data-spine-step]`). Anything else clears it.
 */
export function useEpubSelection() {
  const [selection, setSelection] = useState<EpubSelection | null>(null);

  const capture = useCallback(() => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      setSelection(null);
      return;
    }
    const range = sel.getRangeAt(0);
    const articleOf = (n: Node) =>
      (n.nodeType === Node.ELEMENT_NODE ? (n as Element) : n.parentElement)?.closest<HTMLElement>("article[data-spine-step]") ?? null;
    const article = articleOf(range.startContainer);
    const text = range.toString().trim();
    if (!article || article !== articleOf(range.endContainer) || !text) {
      setSelection(null);
      return;
    }
    try {
      const cfi = cfiRangeFromSelection(article as unknown as CfiNode, Number(article.dataset.spineStep), {
        startContainer: range.startContainer as unknown as CfiNode,
        startOffset: range.startOffset,
        endContainer: range.endContainer as unknown as CfiNode,
        endOffset: range.endOffset,
      });
      const rect = range.getBoundingClientRect();
      setSelection({ cfi, text, chapterTitle: article.dataset.chapterTitle ?? "", x: rect.left + rect.width / 2, y: rect.top });
    } catch {
      setSelection(null);
    }
  }, []);

  const clear = useCallback(() => {
    window.getSelection()?.removeAllRanges();
    setSelection(null);
  }, []);

  return { selection, capture, clear, dismiss: () => setSelection(null) };
}
