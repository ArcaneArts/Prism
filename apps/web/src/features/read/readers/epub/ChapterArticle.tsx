import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { AnnotationDto } from "@prism/api-client";
import { cfiSpineStep, resolveCfiRange, type CfiNode, type EpubChapter } from "@prism/player";
import { HIGHLIGHT_CSS } from "../../../../lib/useAnnotations";

interface HighlightBox {
  id: string;
  color: string;
  hasNote: boolean;
  rects: { l: number; t: number; w: number; h: number }[];
}

/**
 * One rendered spine item (`<body>` contents) plus a non-mutating highlight overlay: CFI ranges
 * are resolved against the live DOM and painted as rectangles behind the text, so the chapter's
 * DOM (and therefore every other CFI) is never altered.
 */
export function ChapterArticle({
  chapter,
  annotations,
  layoutKey,
  className,
}: {
  chapter: EpubChapter;
  annotations: AnnotationDto[];
  layoutKey: string;
  className: string;
}) {
  const ref = useRef<HTMLElement | null>(null);
  const spineStep = cfiSpineStep(chapter.cfi);
  const [boxes, setBoxes] = useState<HighlightBox[]>([]);
  const html = useMemo(() => ({ __html: chapter.html }), [chapter.html]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const compute = () => {
      const base = el.getBoundingClientRect();
      const out: HighlightBox[] = [];
      for (const a of annotations) {
        if (a.locator.type !== "epub_cfi" || a.kind === "bookmark") continue;
        if (cfiSpineStep(a.locator.cfi_range) !== spineStep) continue;
        const r = resolveCfiRange(el as unknown as CfiNode, a.locator.cfi_range);
        if (!r) continue;
        const range = document.createRange();
        try {
          range.setStart(r.startNode as unknown as Node, r.startOffset);
          range.setEnd(r.endNode as unknown as Node, r.endOffset);
        } catch {
          continue;
        }
        const rects = Array.from(range.getClientRects())
          .filter((x) => x.width > 0.5 && x.height > 0.5)
          .map((x) => ({ l: x.left - base.left, t: x.top - base.top, w: x.width, h: x.height }));
        out.push({ id: a.id, color: a.color ?? "yellow", hasNote: Boolean(a.note_markdown), rects });
      }
      setBoxes(out);
    };
    compute();
    const ro = new ResizeObserver(compute);
    ro.observe(el);
    return () => ro.disconnect();
  }, [annotations, spineStep, html, layoutKey]);

  return (
    <div className="relative">
      <div className="pointer-events-none absolute inset-0" aria-hidden>
        {boxes.map((b) => (
          <div
            key={b.id}
            data-testid={`epub-highlight-${b.id}`}
            data-color={b.color}
            data-has-note={b.hasNote ? "true" : "false"}
            data-rects={b.rects.length}
          >
            {b.rects.map((r, i) => (
              <div
                key={i}
                className="absolute rounded-[3px]"
                style={{
                  left: r.l,
                  top: r.t,
                  width: r.w,
                  height: r.h,
                  background: HIGHLIGHT_CSS[b.color] ?? HIGHLIGHT_CSS.yellow,
                  borderBottom: b.hasNote ? "2px dotted rgba(167, 139, 250, 0.9)" : undefined,
                }}
              />
            ))}
          </div>
        ))}
      </div>
      <article
        ref={ref}
        className={`relative ${className}`}
        data-spine-step={spineStep ?? undefined}
        data-chapter-title={chapter.title}
        dangerouslySetInnerHTML={html}
      />
    </div>
  );
}
