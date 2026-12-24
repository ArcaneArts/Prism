/** A publisher-sized page. Styles belong only to its isolated document. */
export interface EpubPage {
  width: number;
  height: number;
  styles: string[];
  body: Record<string, string>;
}

function attr(tag: string, name: string): string {
  return tag.match(new RegExp(`\\s${name}\\s*=\\s*(["'])(.*?)\\1`, "i"))?.[2]?.trim() ?? "";
}

function size(width = 0, height = 0) {
  return Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0
    ? { width, height }
    : undefined;
}

function viewport(value: string) {
  const dimension = (name: string) =>
    Number(value.match(new RegExp(`(?:^|[\\s,;])${name}\\s*=\\s*(\\d+(?:\\.\\d+)?)(?=$|[\\s,;])`, "i"))?.[1]);
  return size(dimension("width"), dimension("height"));
}

export function epubLayout(opf: string, displayOptions: string) {
  // EPUB 2 publishers used fixed-layout and original-resolution before rendition:layout.
  let fixed = /<option\s+name=["']fixed-layout["']\s*>\s*true\s*<\/option>/i.test(displayOptions);
  let resolution;
  for (const [tag] of opf.matchAll(/<(?:[\w-]+:)?meta\b[^>]*>/gi)) {
    const name = attr(tag, "name");
    const content = attr(tag, "content");
    if (name === "fixed-layout") fixed = content === "true";
    if (name === "original-resolution") {
      const [width, height] = content.split(/x/i).map(Number);
      resolution = size(width, height);
    }
  }
  const layout = opf.match(/<(?:[\w-]+:)?meta\b[^>]*\sproperty\s*=\s*["']rendition:layout["'][^>]*>\s*([\w-]+)/i);
  if (layout) fixed = layout[1] === "pre-paginated";
  return { fixed, resolution };
}

export function fixedPage(
  xhtml: string,
  resolution: ReturnType<typeof size>,
  loadSheet: (href: string) => string | null,
  inline: (text: string) => string,
): EpubPage | undefined {
  const head = xhtml.match(/<head\b[^>]*>([\s\S]*?)<\/head>/i)?.[1] ?? "";
  const meta = Array.from(head.matchAll(/<meta\b[^>]*>/gi), ([tag]) => tag)
    .find((tag) => attr(tag, "name").toLowerCase() === "viewport");
  const svg = xhtml.match(/<svg\b[^>]*>/i)?.[0];
  const viewBox = svg && attr(svg, "viewBox").split(/[\s,]+/).map(Number);
  const dimensions = viewport(attr(meta ?? "", "content")) ?? resolution ??
    (viewBox ? size(viewBox[2], viewBox[3]) : undefined);
  if (!dimensions) return;

  const styles: string[] = [];
  for (const [tag, css] of xhtml.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>|<link\b[^>]*>/gi)) {
    if (css !== undefined) {
      styles.push(inline(css.replace(/<!\[CDATA\[|\]\]>/g, "")));
    } else if (attr(tag, "rel").toLowerCase() === "stylesheet") {
      const sheet = loadSheet(attr(tag, "href"));
      if (sheet) styles.push(sheet);
    }
  }
  const bodyTag = xhtml.match(/<body\b[^>]*>/i)?.[0] ?? "";
  const body: Record<string, string> = {};
  for (const name of ["id", "class", "style", "dir", "lang"]) {
    const value = attr(bodyTag, name);
    if (value) body[name] = name === "style" ? inline(value) : value;
  }
  return { ...dimensions, styles, body };
}
