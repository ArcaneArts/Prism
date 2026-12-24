import { useCallback, useRef, useState } from "react";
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

  const selected = useRef<Selection | null>(null);
  const captureIn = useCallback((frame?: HTMLIFrameElement) => {
    const sel = (frame ? frame.contentWindow : window)?.getSelection();
    selected.current = sel ?? null;
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      setSelection(null);
      return;
    }
    const range = sel.getRangeAt(0);
    const articleOf = (n: Node) => frame ? frame.contentDocument?.body :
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
      const bounds = frame?.getBoundingClientRect();
      const scale = frame && bounds ? bounds.width / frame.offsetWidth : 1;
      setSelection({
        cfi, text, chapterTitle: article.dataset.chapterTitle ?? "",
        x: (bounds?.left ?? 0) + (rect.left + rect.width / 2) * scale,
        y: (bounds?.top ?? 0) + rect.top * scale,
      });
    } catch {
      setSelection(null);
    }
  }, []);

  const clear = useCallback(() => {
    selected.current?.removeAllRanges();
    selected.current = null;
    setSelection(null);
  }, []);

  return { selection, capture: () => captureIn(), captureFrame: captureIn, clear, dismiss: () => setSelection(null) };
}
