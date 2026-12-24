import { useEffect, useLayoutEffect, useMemo, useState } from "react";
import type { AnnotationDto } from "@prism/api-client";
import { cfiSpineStep, resolveCfiRange, type CfiNode, type EpubChapter } from "@prism/player";
import { HIGHLIGHT_CSS } from "../../../../lib/useAnnotations";

interface HighlightBox {
  id: string;
  color: string;
  hasNote: boolean;
  rects: { l: number; t: number; w: number; h: number }[];
}

const EPUB_CONTENT_CLASSES =
  "[&_img]:mx-auto [&_img]:my-4 [&_img]:h-auto [&_img]:max-h-[78vh] [&_img]:max-w-full [&_img]:rounded " +
  "[&_svg]:mx-auto [&_svg]:my-4 [&_svg]:h-auto [&_svg]:max-h-[78vh] [&_svg]:max-w-full " +
  "[&_p]:mb-4 [&_h1]:mb-4 [&_h1]:text-2xl [&_h1]:font-semibold [&_h2]:mb-3 [&_h2]:text-xl [&_h2]:font-semibold " +
  "[&_h3]:mb-2 [&_h3]:text-lg [&_h3]:font-medium [&_blockquote]:border-l-2 [&_blockquote]:border-current/20 [&_blockquote]:pl-4 [&_blockquote]:italic";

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
  onNavigateHref,
}: {
  chapter: EpubChapter;
  annotations: AnnotationDto[];
  layoutKey: string;
  className: string;
  onNavigateHref?: (href: string) => void;
}) {
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const spineStep = cfiSpineStep(chapter.cfi);
  const [brokenImages, setBrokenImages] = useState(0);
  const html = useMemo(() => ({ __html: chapter.html }), [chapter.html]);

  useEffect(() => {
    setBrokenImages(0);
    const el = root;
    if (!el) return;
    const onImgError = (e: Event) => {
      if (e.target instanceof HTMLImageElement) {
        setBrokenImages((n) => n + 1);
      }
    };
    el.addEventListener("error", onImgError, true);
    return () => el.removeEventListener("error", onImgError, true);
  }, [html, root]);

  const missingCount = (chapter.missingAssets?.length ?? 0) + brokenImages;

  return (
    <div className="relative">
      {missingCount > 0 && (
        <div
          role="status"
          className="mb-4 rounded-lg bg-warn-box px-3 py-2 text-xs text-warn"
          data-testid="epub-missing-assets"
        >
          {chapter.missingAssets && chapter.missingAssets.length > 0
            ? `Some embedded media referenced by this chapter was not found in the EPUB archive (${chapter.missingAssets.slice(0, 3).join(", ")}).`
            : `${brokenImages} embedded image${brokenImages === 1 ? "" : "s"} in this chapter could not be decoded.`}
        </div>
      )}
      <ChapterHighlights root={root} annotations={annotations} spineStep={spineStep} layoutKey={layoutKey} />
      <article
        ref={setRoot}
        className={`relative select-text ${EPUB_CONTENT_CLASSES} ${className}`}
        data-spine-step={spineStep ?? undefined}
        data-chapter-title={chapter.title}
        onClick={(e) => {
          if (!onNavigateHref || !(e.target instanceof Element)) return;
          const anchor = e.target.closest("a[href]");
          if (!anchor) return;
          const href = anchor.getAttribute("href");
          if (!href || /^(?:https?:|mailto:|tel:)/i.test(href)) return;
          e.preventDefault();
          onNavigateHref(href);
        }}
        dangerouslySetInnerHTML={html}
      />
    </div>
  );
}

export function ChapterHighlights({ root, annotations, spineStep, layoutKey }: {
  root: HTMLElement | null;
  annotations: AnnotationDto[];
  spineStep: number | null;
  layoutKey: string;
}) {
  const [boxes, setBoxes] = useState<HighlightBox[]>([]);
  useLayoutEffect(() => {
    const el = root;
    if (!el) return;
    const compute = () => {
      const base = el === el.ownerDocument.body ? { left: 0, top: 0 } : el.getBoundingClientRect();
      const out: HighlightBox[] = [];
      for (const a of annotations) {
        if (a.locator.type !== "epub_cfi" || a.kind === "bookmark") continue;
        if (cfiSpineStep(a.locator.cfi_range) !== spineStep) continue;
        const r = resolveCfiRange(el as unknown as CfiNode, a.locator.cfi_range);
        if (!r) continue;
        const range = el.ownerDocument.createRange();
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
    const fonts = el.ownerDocument.fonts;
    fonts.addEventListener("loadingdone", compute);
    el.addEventListener("load", compute, true);
    return () => {
      ro.disconnect();
      fonts.removeEventListener("loadingdone", compute);
      el.removeEventListener("load", compute, true);
    };
  }, [root, annotations, spineStep, layoutKey]);

  return (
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
  );
}
