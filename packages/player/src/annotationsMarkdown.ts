/**
 * Canonical ordering + Markdown export for highlights / bookmarks / notes.
 *
 * Twin of `prism_protocol::annotations_md` (Rust); both are pinned to the golden fixture in
 * `tests/fixtures/annotations/`, so an offline export generated here is byte-identical to the
 * worker's `/annotations/export` download.
 */
import type { AnnotationDto, AnnotationKind, AnnotationLocatorDto, PdfRectDto } from "@prism/api-client";
import { compareCfi } from "./epubCfi";

const LOCATOR_RANK: Record<AnnotationLocatorDto["type"], number> = { epub_cfi: 0, pdf_page: 1, audio_time: 2 };

function pdfTopLeft(rects: PdfRectDto[]): [number, number] {
  let y = Infinity;
  for (const r of rects) y = Math.min(y, r.y);
  let x = Infinity;
  for (const r of rects) if (r.y <= y + 0.005) x = Math.min(x, r.x);
  return [Number.isFinite(y) ? y : 0, Number.isFinite(x) ? x : 0];
}

const cmp = (a: number | string, b: number | string) => (a < b ? -1 : a > b ? 1 : 0);

/** Reading order: EPUB by CFI, PDF by page then top-left, audio by time; then created_at, id. */
export function compareAnnotations(a: AnnotationDto, b: AnnotationDto): number {
  const la = a.locator;
  const lb = b.locator;
  let byLocator: number;
  if (la.type === "epub_cfi" && lb.type === "epub_cfi") {
    byLocator = Math.sign(compareCfi(la.cfi_range, lb.cfi_range));
  } else if (la.type === "pdf_page" && lb.type === "pdf_page") {
    const [ya, xa] = pdfTopLeft(la.rects);
    const [yb, xb] = pdfTopLeft(lb.rects);
    byLocator = cmp(la.page_number, lb.page_number) || cmp(ya, yb) || cmp(xa, xb);
  } else if (la.type === "audio_time" && lb.type === "audio_time") {
    byLocator = cmp(la.position_ms, lb.position_ms);
  } else {
    byLocator = cmp(LOCATOR_RANK[la.type], LOCATOR_RANK[lb.type]);
  }
  return byLocator || cmp(Date.parse(a.created_at), Date.parse(b.created_at)) || cmp(a.id, b.id);
}

/** `h:mm:ss` */
export function formatTimestamp(ms: number): string {
  const s = Math.floor(Math.max(0, ms) / 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${Math.floor(s / 3600)}:${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`;
}

const nonEmpty = (s: string | null | undefined) => {
  const t = s?.trim();
  return t ? t : null;
};

export function sectionHeading(a: AnnotationDto): string {
  const chapter = nonEmpty(a.chapter_title);
  switch (a.locator.type) {
    case "epub_cfi":
      return chapter ?? "Untitled section";
    case "pdf_page":
      return chapter ?? `Page ${a.locator.page_number}`;
    case "audio_time":
      return chapter ?? "Bookmarks";
  }
}

const KIND_LABEL: Record<AnnotationKind, string> = { highlight: "Highlight", bookmark: "Bookmark", note: "Note" };

/** Location suffix used in the meta line (and handy for UI lists). */
export function locationLabel(locator: AnnotationLocatorDto): string | null {
  switch (locator.type) {
    case "epub_cfi":
      return null;
    case "pdf_page":
      return `p. ${locator.page_number}`;
    case "audio_time": {
      const end = locator.end_position_ms;
      return end != null && end > locator.position_ms
        ? `${formatTimestamp(locator.position_ms)}–${formatTimestamp(end)}`
        : formatTimestamp(locator.position_ms);
    }
  }
}

function metaLine(a: AnnotationDto): string {
  const parts = [KIND_LABEL[a.kind]];
  const loc = locationLabel(a.locator);
  if (loc) parts.push(loc);
  const color = nonEmpty(a.color);
  if (color) parts.push(color);
  parts.push(new Date(a.created_at).toISOString().slice(0, 10)); // UTC date, like the worker
  return `<sub>${parts.join(" · ")}</sub>`;
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** Markdown for one title. `level` is the title's heading level. Tombstones are skipped. */
export function annotationsToMarkdown(
  title: string,
  author: string | null | undefined,
  annotations: AnnotationDto[],
  level = 1
): string {
  const live = annotations.filter((a) => !a.deleted_at).sort(compareAnnotations);
  const h = "#".repeat(Math.max(1, level));
  let out = `${h} ${title.trim()}\n\n`;
  const count = plural(live.length, "annotation", "annotations");
  const by = nonEmpty(author);
  out += by ? `_${by} · ${count}_\n\n` : `_${count}_\n\n`;
  let section: string | null = null;
  for (const a of live) {
    const heading = sectionHeading(a);
    if (heading !== section) {
      out += `${h}# ${heading}\n\n`;
      section = heading;
    }
    const text = nonEmpty(a.selected_text);
    if (text) {
      out += text
        .split(/\r?\n/)
        .map((l) => {
          const line = l.trimEnd();
          return line ? `> ${line}` : ">";
        })
        .join("\n");
      out += "\n\n";
    }
    const note = nonEmpty(a.note_markdown);
    if (note) out += `${note}\n\n`;
    out += `${metaLine(a)}\n\n`;
  }
  return `${out.trimEnd()}\n`;
}
