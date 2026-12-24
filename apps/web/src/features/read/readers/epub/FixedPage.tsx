import { useEffect, useRef, useState } from "react";
import type { AnnotationDto } from "@prism/api-client";
import { cfiSpineStep, type EpubChapter } from "@prism/player";
import { ChapterHighlights } from "./ChapterArticle";

// WebKit needs allow-scripts even for event listeners attached by the parent.
// The frame loads only this constant shell. Its CSP forbids all page scripts,
// including inline handlers, before we insert any book content or styles.
const SHELL = `<!doctype html><html><head>
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'none'; img-src data:; font-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<style>html, body { margin: 0; width: 100%; height: 100%; overflow: hidden }
body { background: white; -webkit-text-size-adjust: none }
body > svg:only-child { width: 100%; height: 100% }
a[role=link] { cursor: pointer }</style></head><body></body></html>`;

function populate(doc: Document, chapter: EpubChapter, page: NonNullable<EpubChapter["page"]>) {
  const template = doc.createElement("template");
  template.innerHTML = chapter.html;
  const content = template.content;
  content.querySelectorAll("script, link, style, base, meta, iframe, embed, object, form, animate, set").forEach(node => node.remove());
  for (const node of content.querySelectorAll("*")) {
    for (const attr of node.getAttributeNames()) {
      if (/^on/i.test(attr) || attr === "autofocus") node.removeAttribute(attr);
    }
  }
  for (const anchor of content.querySelectorAll("a, area")) {
    const href = anchor.getAttribute("href") ?? anchor.getAttribute("xlink:href");
    anchor.removeAttribute("href");
    anchor.removeAttribute("xlink:href");
    if (href && !/^(?:[a-z][\w+.-]*:|\/\/)/i.test(href.trim())) {
      anchor.setAttribute("data-book-link", href);
      anchor.setAttribute("role", "link");
      anchor.setAttribute("tabindex", "0");
    }
  }
  for (const css of page.styles) {
    const style = doc.createElement("style");
    style.textContent = css;
    doc.head.append(style);
  }
  for (const [name, value] of Object.entries(page.body)) doc.body.setAttribute(name, value);
  doc.body.dataset.spineStep = String(cfiSpineStep(chapter.cfi));
  doc.body.dataset.chapterTitle = chapter.title;
  doc.body.replaceChildren(content);
}

export function FixedPage({ chapter, page, annotations, scale, onCapture, onNavigateHref }: {
  chapter: EpubChapter;
  page: NonNullable<EpubChapter["page"]>;
  annotations: AnnotationDto[];
  scale: number;
  onCapture: (frame: HTMLIFrameElement) => void;
  onNavigateHref: (href: string) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const [nearby, setNearby] = useState(false);
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const spineStep = cfiSpineStep(chapter.cfi);

  // Keep the right scroll extent for every page without loading a whole book of frames.
  useEffect(() => {
    const observer = new IntersectionObserver(([entry]) => {
      setNearby(Boolean(entry?.isIntersecting));
      if (!entry?.isIntersecting) setRoot(null);
    }, { rootMargin: "100% 0px" });
    observer.observe(host.current!);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!root) return;
    const doc = root.ownerDocument;
    const capture = () => {
      const frame = doc.defaultView?.frameElement;
      if (frame instanceof HTMLIFrameElement) onCapture(frame);
    };
    const activate = (event: MouseEvent | KeyboardEvent) => {
      if ("key" in event && event.key !== "Enter") return;
      const href = (event.target as Element).closest?.("[data-book-link]")?.getAttribute("data-book-link");
      if (!href) return;
      event.preventDefault();
      onNavigateHref(href);
    };
    doc.addEventListener("mouseup", capture);
    doc.addEventListener("keyup", capture);
    doc.addEventListener("touchend", capture);
    doc.addEventListener("click", activate);
    doc.addEventListener("keydown", activate);
    return () => {
      doc.removeEventListener("mouseup", capture);
      doc.removeEventListener("keyup", capture);
      doc.removeEventListener("touchend", capture);
      doc.removeEventListener("click", activate);
      doc.removeEventListener("keydown", activate);
    };
  }, [root, onCapture, onNavigateHref]);

  return (
    <div ref={host} className="relative mx-auto overflow-hidden" data-spine-step={spineStep ?? undefined}
      style={{ width: page.width * scale, height: page.height * scale }}>
      {chapter.missingAssets?.length ? (
        <p role="status" className="absolute inset-x-0 bottom-0 z-10 bg-warn-box p-2 text-xs text-warn" data-testid="epub-missing-assets">
          Some images or styles are missing from this page.
        </p>
      ) : null}
      {nearby && (
        <div className="absolute left-0 top-0 origin-top-left" style={{ width: page.width, height: page.height, transform: `scale(${scale})` }}>
          <iframe
            title={chapter.title}
            sandbox="allow-same-origin allow-scripts"
            srcDoc={SHELL}
            className="block size-full border-0"
            onLoad={event => {
              const doc = event.currentTarget.contentDocument;
              if (!doc) return;
              populate(doc, chapter, page);
              setRoot(doc.body);
            }}
          />
          <ChapterHighlights root={root} annotations={annotations} spineStep={spineStep} layoutKey={chapter.href} />
        </div>
      )}
    </div>
  );
}
