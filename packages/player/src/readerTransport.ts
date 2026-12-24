import { unzipSync, strFromU8 } from "fflate";
import { epubLayout, fixedPage, type EpubPage } from "./epubLayout";
import type { S3DecryptionParamsDto } from "@prism/api-client";
import {
  PRISM_CRYPT_HEADER_LEN,
  PRISM_CRYPT_TAG_LEN,
  base64ToBytes,
  buildPrismCryptHeader,
  fetchCiphertext,
  mapPlaintextRangeToCiphertext,
  reportDecryptionError,
} from "./prismcrypt";

const NONCE_DOMAIN = new TextEncoder().encode("prismcrypt-v1-nonce");

function u64LeBytes(value: number): Uint8Array {
  const buf = new ArrayBuffer(8);
  const view = new DataView(buf);
  view.setBigUint64(0, BigInt(value), true);
  return new Uint8Array(buf);
}

async function deriveChunkNonce(
  fileSalt: Uint8Array,
  chunkIndex: number
): Promise<Uint8Array<ArrayBuffer>> {
  const input = new Uint8Array(NONCE_DOMAIN.length + fileSalt.length + 8);
  input.set(NONCE_DOMAIN, 0);
  input.set(fileSalt, NONCE_DOMAIN.length);
  input.set(u64LeBytes(chunkIndex), NONCE_DOMAIN.length + fileSalt.length);
  const digest = await crypto.subtle.digest("SHA-256", input);
  return new Uint8Array(digest.slice(0, 12));
}

function buildChunkAad(
  headerRaw: Uint8Array,
  chunkIndex: number,
  isFinal: boolean
): Uint8Array<ArrayBuffer> {
  const aad = new Uint8Array(new ArrayBuffer(PRISM_CRYPT_HEADER_LEN + 9));
  aad.set(headerRaw, 0);
  aad.set(u64LeBytes(chunkIndex), PRISM_CRYPT_HEADER_LEN);
  aad[PRISM_CRYPT_HEADER_LEN + 8] = isFinal ? 1 : 0;
  return aad;
}

/**
 * Progressive byte-range reader over a `PrismCrypt v1` AES-256-GCM encrypted S3 object.
 * Fetches ONLY the aligned 64 KiB encrypted chunks needed for each plaintext `[begin, end)`
 * request directly from the S3 Presigned URL (zero worker media bandwidth!) and caches
 * decrypted chunks in memory for instant PDF page/xref reuse.
 */
export class EncryptedS3RangeReader {
  private readonly chunkCache = new Map<number, Uint8Array>();
  private aesKeyPromise: Promise<CryptoKey> | null = null;
  private headerPromise: Promise<Uint8Array<ArrayBuffer>> | null = null;
  private readonly keyBytes: Uint8Array<ArrayBuffer>;
  private readonly saltBytes: Uint8Array<ArrayBuffer>;
  public fetchedBytesTotal = 0;
  public fetchCount = 0;

  /**
   * `maxCachedChunks` bounds the shared cache. In-flight reads keep their own references.
   */
  constructor(
    public readonly presignedUrl: string,
    public readonly params: S3DecryptionParamsDto,
    private readonly fetchImpl: typeof fetch = (input, init) => globalThis.fetch(input, init),
    private readonly options: { maxCachedChunks?: number } = {}
  ) {
    this.keyBytes = base64ToBytes(params.file_key_b64);
    this.saltBytes = base64ToBytes(params.file_salt_b64);
  }

  get plaintextLength(): number {
    return this.params.plaintext_size_bytes;
  }

  private getAesKey(): Promise<CryptoKey> {
    if (!this.aesKeyPromise) {
      this.aesKeyPromise = crypto.subtle.importKey(
        "raw",
        this.keyBytes,
        { name: "AES-GCM" },
        false,
        ["decrypt"]
      );
    }
    return this.aesKeyPromise;
  }

  private getHeader(): Promise<Uint8Array<ArrayBuffer>> {
    if (!this.headerPromise) {
      this.headerPromise = buildPrismCryptHeader(
        this.keyBytes,
        this.saltBytes,
        this.params.chunk_size_bytes
      );
    }
    return this.headerPromise;
  }

  async readRange(begin: number, end: number, signal?: AbortSignal): Promise<Uint8Array<ArrayBuffer>> {
    signal?.throwIfAborted();
    const clampedBegin = Math.max(0, Math.min(begin, this.plaintextLength));
    const clampedEnd = Math.max(clampedBegin, Math.min(end, this.plaintextLength));
    if (clampedBegin === clampedEnd) {
      return new Uint8Array(0);
    }

    const chunkSize = this.params.chunk_size_bytes;
    const plan = mapPlaintextRangeToCiphertext(
      clampedBegin,
      clampedEnd,
      chunkSize,
      this.params.ciphertext_size_bytes
    );

    const chunks = new Map<number, Uint8Array>();
    let missingFirst: number | null = null;
    let missingLast = -1;
    for (let idx = plan.firstChunk; idx <= plan.lastChunk; idx++) {
      const cached = this.chunkCache.get(idx);
      if (cached) {
        chunks.set(idx, cached);
      } else {
        if (missingFirst === null) missingFirst = idx;
        missingLast = idx;
      }
    }

    if (missingFirst !== null) {
      const stride = chunkSize + PRISM_CRYPT_TAG_LEN;
      const fetchStart = PRISM_CRYPT_HEADER_LEN + missingFirst * stride;
      const fetchEndExclusive = Math.min(
        this.params.ciphertext_size_bytes,
        PRISM_CRYPT_HEADER_LEN + (missingLast + 1) * stride
      );
      const ctSlice = await fetchCiphertext({
        fetch: this.fetchImpl, url: this.presignedUrl, start: fetchStart, length: fetchEndExclusive - fetchStart, signal,
      });
      this.fetchedBytesTotal += ctSlice.length;
      this.fetchCount += 1;

      const [aesKey, header] = await Promise.all([
        this.getAesKey(),
        this.getHeader(),
      ]);

      let cursor = 0;
      for (let idx = missingFirst; idx <= missingLast; idx++) {
        signal?.throwIfAborted();
        const isFinal = idx + 1 === plan.totalChunks;
        const remaining = ctSlice.length - cursor;
        const ctLen = isFinal ? remaining : Math.min(stride, remaining);
        const chunkCt = ctSlice.slice(cursor, cursor + ctLen);
        cursor += ctLen;

        if (!chunks.has(idx)) {
          const nonce = await deriveChunkNonce(this.saltBytes, idx);
          const aad = buildChunkAad(header, idx, isFinal);
          const plainBuf = await crypto.subtle.decrypt(
            { name: "AES-GCM", iv: nonce, additionalData: aad },
            aesKey,
            chunkCt
          ).catch(reportDecryptionError);
          const chunk = new Uint8Array(plainBuf);
          chunks.set(idx, chunk);
          this.chunkCache.set(idx, chunk);
          this.evict();
        }
      }
    }

    const out = new Uint8Array(plan.expectedPlaintextLen);
    let writePos = 0;
    for (let idx = plan.firstChunk; idx <= plan.lastChunk; idx++) {
      const plainChunk = chunks.get(idx);
      if (!plainChunk) {
        throw new Error(`Missing decrypted chunk ${idx}`);
      }
      const sliceStart = idx === plan.firstChunk ? plan.leadingPlaintextOffset : 0;
      const remainingToWrite = plan.expectedPlaintextLen - writePos;
      const sliceEnd = Math.min(plainChunk.length, sliceStart + remainingToWrite);
      out.set(plainChunk.subarray(sliceStart, sliceEnd), writePos);
      writePos += sliceEnd - sliceStart;
    }

    return out;
  }

  /** Number of decrypted chunks held in memory. */
  get cachedChunks(): number {
    return this.chunkCache.size;
  }

  private evict(): void {
    const max = this.options.maxCachedChunks;
    if (max === undefined) return;
    for (const idx of this.chunkCache.keys()) {
      if (this.chunkCache.size <= max) break;
      this.chunkCache.delete(idx);
    }
  }
}

export interface EpubChapter {
  index: number;
  href: string;
  title: string;
  html: string;
  plainText: string;
  cfi: string;
  page?: EpubPage;
  /** Relative asset URLs inside this chapter that were missing from the EPUB archive. */
  missingAssets?: string[];
}

export interface EpubTocEntry {
  title: string;
  href: string;
  chapterIndex: number;
  /** Optional `#id` anchor inside the target spine document. */
  fragment?: string | null;
}

export interface ParsedEpubBook {
  title: string;
  author: string | null;
  chapters: EpubChapter[];
  toc: EpubTocEntry[];
}

function safeDecodeUri(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

function dirnameOf(path: string): string {
  const idx = path.lastIndexOf("/");
  return idx >= 0 ? path.slice(0, idx) : "";
}

function normalizeArchivePath(path: string): string {
  const parts = path.replace(/\\/g, "/").replace(/^\/+/, "").split("/");
  const resolved: string[] = [];
  for (const p of parts) {
    if (!p || p === ".") continue;
    if (p === "..") resolved.pop();
    else resolved.push(p);
  }
  return resolved.join("/");
}

function joinArchivePath(baseDir: string, href: string): string {
  const withoutHash = (href.split("#")[0] ?? "").split("?")[0] ?? "";
  const cleanHref = safeDecodeUri(withoutHash).replace(/\\/g, "/");
  if (!cleanHref) return normalizeArchivePath(baseDir);
  if (cleanHref.startsWith("/")) return normalizeArchivePath(cleanHref);
  return normalizeArchivePath(baseDir ? `${baseDir}/${cleanHref}` : cleanHref);
}

function splitHrefAndFragment(href: string): { path: string; fragment: string | null } {
  const hashIdx = href.indexOf("#");
  if (hashIdx < 0) return { path: href, fragment: null };
  const rawFrag = href.slice(hashIdx + 1).trim();
  return {
    path: href.slice(0, hashIdx),
    fragment: rawFrag ? safeDecodeUri(rawFrag) : null,
  };
}

function isExternalOrInlineUrl(url: string): boolean {
  const trimmed = url.trim();
  if (!trimmed || trimmed.startsWith("#")) return true;
  return /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(trimmed);
}

function guessAssetMime(path: string, manifestMime?: string): string {
  if (manifestMime && manifestMime.includes("/") && !manifestMime.includes("octet-stream")) {
    return manifestMime;
  }
  const lower = path.toLowerCase();
  if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".gif")) return "image/gif";
  if (lower.endsWith(".webp")) return "image/webp";
  if (lower.endsWith(".svg")) return "image/svg+xml";
  if (lower.endsWith(".avif")) return "image/avif";
  if (lower.endsWith(".bmp")) return "image/bmp";
  if (lower.endsWith(".woff2")) return "font/woff2";
  if (lower.endsWith(".woff")) return "font/woff";
  if (lower.endsWith(".ttf")) return "font/ttf";
  if (lower.endsWith(".otf")) return "font/otf";
  return "application/octet-stream";
}

function bytesToDataUri(bytes: Uint8Array, mime: string): string {
  // Chunked conversion avoids call-stack overflows on large images.
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return `data:${mime};base64,${btoa(binary)}`;
}

function decodeHtmlEntities(text: string): string {
  return text
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;|&apos;/g, "'")
    .replace(/&#(\d+);/g, (_, n: string) => String.fromCodePoint(Number(n)))
    .replace(/&#x([0-9a-f]+);/gi, (_, h: string) => String.fromCodePoint(parseInt(h, 16)));
}

function stripTagsToText(html: string): string {
  return decodeHtmlEntities(
    html
      .replace(/<script[\s\S]*?<\/script>/gi, " ")
      .replace(/<style[\s\S]*?<\/style>/gi, " ")
      .replace(/<[^>]+>/g, " "),
  )
    .replace(/\s+/g, " ")
    .trim();
}

const NON_VOID_SELF_CLOSING = new Set([
  "a",
  "article",
  "aside",
  "b",
  "blockquote",
  "caption",
  "cite",
  "code",
  "dd",
  "div",
  "dl",
  "dt",
  "em",
  "figcaption",
  "figure",
  "footer",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "header",
  "i",
  "li",
  "main",
  "nav",
  "ol",
  "p",
  "pre",
  "q",
  "section",
  "small",
  "span",
  "strong",
  "sub",
  "sup",
  "table",
  "tbody",
  "td",
  "tfoot",
  "th",
  "thead",
  "tr",
  "u",
  "ul",
]);

function extractBodyHtml(xhtml: string): string {
  const match = xhtml.match(/<(?:[\w-]+:)?body\b[^>]*>([\s\S]*?)<\/(?:[\w-]+:)?body>/i);
  const body = match?.[1] ?? xhtml.replace(/<\?xml[\s\S]*?\?>/gi, "").replace(/<!DOCTYPE[\s\S]*?>/gi, "");
  // Strip executable scripts and embedded stylesheets so the reader's theme stays continuous and readable.
  const clean = body
    .replace(/<script\b[\s\S]*?<\/script>/gi, "")
    .replace(/<script\b[^>]*\/\s*>/gi, "")
    .replace(/<style\b[\s\S]*?<\/style>/gi, "");
  // XHTML allows `<div class="spacer"/>` and `<a id="p1"/>`, which HTML5 parsers treat as unclosed tags.
  return clean.replace(/<([a-z][a-z0-9]*)(\b[^>]*?)\/\s*>/gi, (full, tag: string, attrs: string) =>
    NON_VOID_SELF_CLOSING.has(tag.toLowerCase()) ? `<${tag}${attrs}></${tag}>` : full,
  );
}

function extractFirstTagText(xml: string, localName: string): string | null {
  const re = new RegExp(`<(?:[\\w-]+:)?${localName}\\b[^>]*>([\\s\\S]*?)<\\/(?:[\\w-]+:)?${localName}>`, "i");
  const m = xml.match(re);
  return m?.[1] ? stripTagsToText(m[1]) : null;
}

function detectArchiveDrm(readText: (path: string) => string | null): boolean {
  if (readText("META-INF/rights.xml") !== null || readText("META-INF/license.lcpl") !== null) {
    return true;
  }
  const encXml = readText("META-INF/encryption.xml");
  if (!encXml) return false;
  const lower = encXml.toLowerCase();
  const hasXmlEnc = lower.includes("xmlenc#aes") || lower.includes("xmlenc#rsa");
  const onlyFontObfuscation =
    !hasXmlEnc &&
    (lower.includes("idpf.org/2008/embedding") || lower.includes("ns.adobe.com/pdf/enc#rc"));
  return hasXmlEnc || !onlyFontObfuscation;
}

/**
 * Unpacks an EPUB 2/3 archive in-browser using `fflate` and extracts spine chapters
 * (with embedded archive images resolved to inline data URIs), plain text for search,
 * and EPUB 3 nav / EPUB 2 NCX TOC links including `#fragment` anchors.
 */
export function parseEpubArchive(epubBytes: Uint8Array): ParsedEpubBook {
  let files: Record<string, Uint8Array>;
  try {
    files = unzipSync(epubBytes);
  } catch {
    throw new Error("Could not open this EPUB: the file is not a valid ZIP/EPUB archive.");
  }

  const normalizedEntries = new Map<string, Uint8Array>();
  const lowerEntries = new Map<string, Uint8Array>();
  for (const [rawKey, data] of Object.entries(files)) {
    const norm = normalizeArchivePath(rawKey);
    normalizedEntries.set(norm, data);
    lowerEntries.set(norm.toLowerCase(), data);
    const decoded = normalizeArchivePath(safeDecodeUri(rawKey));
    if (!normalizedEntries.has(decoded)) normalizedEntries.set(decoded, data);
    if (!lowerEntries.has(decoded.toLowerCase())) lowerEntries.set(decoded.toLowerCase(), data);
  }

  const readBytes = (path: string): Uint8Array | null => {
    const norm = normalizeArchivePath(path);
    return (
      normalizedEntries.get(norm) ??
      normalizedEntries.get(normalizeArchivePath(safeDecodeUri(norm))) ??
      lowerEntries.get(norm.toLowerCase()) ??
      lowerEntries.get(normalizeArchivePath(safeDecodeUri(norm)).toLowerCase()) ??
      null
    );
  };
  const readText = (path: string): string | null => {
    const entry = readBytes(path);
    return entry ? strFromU8(entry) : null;
  };

  const hasDrm = detectArchiveDrm(readText);

  const containerXml = readText("META-INF/container.xml") ?? "";
  const rootfileMatch = containerXml.match(/full-path\s*=\s*["']([^"']+)["']/i);
  let opfPath = rootfileMatch?.[1] ? normalizeArchivePath(safeDecodeUri(rootfileMatch[1])) : "";
  if (!opfPath || !readBytes(opfPath)) {
    const fallbackOpf = Object.keys(files).find((k) => k.toLowerCase().endsWith(".opf"));
    if (fallbackOpf) {
      opfPath = normalizeArchivePath(fallbackOpf);
    } else if (!containerXml) {
      throw new Error("Invalid EPUB format: missing META-INF/container.xml and OPF package file.");
    } else {
      throw new Error(
        `Invalid EPUB format: package file "${opfPath || "content.opf"}" was not found inside the archive.`,
      );
    }
  }

  const opfDir = dirnameOf(opfPath);
  const opfXml = readText(opfPath);
  if (!opfXml) {
    throw new Error(`Invalid EPUB format: package file "${opfPath}" could not be read.`);
  }

  const title = extractFirstTagText(opfXml, "title") ?? "Untitled Book";
  const author = extractFirstTagText(opfXml, "creator");

  // Parse manifest items
  const manifest = new Map<string, { href: string; mediaType: string; properties: string }>();
  const pathMime = new Map<string, string>();
  const itemRegex = /<(?:[\w-]+:)?item\b([^>]+)\/?\s*>/gi;
  let itemMatch: RegExpExecArray | null;
  let navHref: string | null = null;
  let ncxHref: string | null = null;
  while ((itemMatch = itemRegex.exec(opfXml)) !== null) {
    const attrs = itemMatch[1] ?? "";
    const id = attrs.match(/\bid\s*=\s*["']([^"']+)["']/i)?.[1];
    const href = attrs.match(/\bhref\s*=\s*["']([^"']+)["']/i)?.[1];
    const mediaType = attrs.match(/\bmedia-type\s*=\s*["']([^"']+)["']/i)?.[1] ?? "";
    const properties = attrs.match(/\bproperties\s*=\s*["']([^"']+)["']/i)?.[1] ?? "";
    if (id && href) {
      manifest.set(id, { href, mediaType, properties });
      const resolved = joinArchivePath(opfDir, href);
      pathMime.set(resolved.toLowerCase(), mediaType);
      if (properties.split(/\s+/).includes("nav")) {
        navHref = href;
      }
      if (mediaType.toLowerCase() === "application/x-dtbncx+xml") {
        ncxHref = href;
      }
    }
  }

  // Spine `<spine toc="ncx">` fallback for EPUB 2 NCX lookup
  const spineTocId = opfXml.match(/<(?:[\w-]+:)?spine\b[^>]*\btoc\s*=\s*["']([^"']+)["']/i)?.[1];
  if (!ncxHref && spineTocId) {
    ncxHref = manifest.get(spineTocId)?.href ?? null;
  }

  // Parse spine order
  const layout = epubLayout(opfXml, readText("META-INF/com.apple.ibooks.display-options.xml") ?? "");
  const spine: { idref: string; fixed: boolean }[] = [];
  const itemrefRegex = /<(?:[\w-]+:)?itemref\b([^>]+)\/?\s*>/gi;
  let refMatch: RegExpExecArray | null;
  while ((refMatch = itemrefRegex.exec(opfXml)) !== null) {
    const idref = refMatch[1]?.match(/\bidref\s*=\s*["']([^"']+)["']/i)?.[1];
    if (!idref) continue;
    const properties = refMatch[1]?.match(/\bproperties\s*=\s*["']([^"']+)["']/i)?.[1]?.split(/\s+/);
    const fixed = properties?.includes("rendition:layout-pre-paginated") ||
      (layout.fixed && !properties?.includes("rendition:layout-reflowable"));
    spine.push({ idref, fixed });
  }

  const dataUriCache = new Map<string, string>();
  const resolveAssetDataUri = (baseDir: string, rawRef: string): string | null => {
    const resolved = joinArchivePath(baseDir, rawRef);
    const cacheKey = resolved.toLowerCase();
    const cached = dataUriCache.get(cacheKey);
    if (cached) return cached;
    const bytes = readBytes(resolved);
    if (!bytes) return null;
    const mime = guessAssetMime(resolved, pathMime.get(cacheKey));
    const uri = bytesToDataUri(bytes, mime);
    dataUriCache.set(cacheKey, uri);
    return uri;
  };

  const inlineChapterAssets = (html: string, chapterDir: string): { html: string; missing: string[] } => {
    const missing = new Set<string>();
    const rewriteAttr = (rawUrl: string): string => {
      if (isExternalOrInlineUrl(rawUrl)) return rawUrl;
      const inlined = resolveAssetDataUri(chapterDir, rawUrl);
      if (inlined) return inlined;
      missing.add(rawUrl);
      return rawUrl;
    };

    // Rewrite every URL attribute inside `<img>`, SVG `<image>`, `<source>`, `<video>`, `<audio>`.
    let out = html.replace(
      /<(?:img|image|source|video|audio)\b[^>]*>/gi,
      (tag) =>
        tag
          .replace(
            /(\b(?:xlink:href|href|src|poster)\s*=\s*)(["'])([^"']+)\2/gi,
            (full, prefix: string, quote: string, val: string) => {
              if (isExternalOrInlineUrl(val)) return full;
              return `${prefix}${quote}${rewriteAttr(val)}${quote}`;
            },
          )
          .replace(
            /(\bsrcset\s*=\s*)(["'])([^"']+)\2/gi,
            (_full, prefix: string, quote: string, val: string) => {
              const rewritten = val
                .split(",")
                .map((part) => {
                  const trimmed = part.trim();
                  if (!trimmed) return trimmed;
                  const spaceIdx = trimmed.search(/\s/);
                  if (spaceIdx < 0) return rewriteAttr(trimmed);
                  const urlPart = trimmed.slice(0, spaceIdx);
                  const desc = trimmed.slice(spaceIdx);
                  return `${rewriteAttr(urlPart)}${desc}`;
                })
                .join(", ");
              return `${prefix}${quote}${rewritten}${quote}`;
            },
          ),
    );
    // Rewrite inline `style="... url(...) ..."` references
    out = out.replace(
      /\burl\(\s*(['"]?)([^)'"]+)\1\s*\)/gi,
      (full, quote: string, val: string) => {
        if (isExternalOrInlineUrl(val)) return full;
        const inlined = resolveAssetDataUri(chapterDir, val);
        if (!inlined) {
          missing.add(val);
          return full;
        }
        return `url(${quote || '"'}${inlined}${quote || '"'})`;
      },
    );

    return { html: out, missing: [...missing] };
  };

  const chapters: EpubChapter[] = [];
  const hrefToChapterIndex = new Map<string, number>();

  const registerChapterPath = (raw: string, idx: number) => {
    const norm = normalizeArchivePath(safeDecodeUri(raw.split("#")[0] ?? raw));
    if (!norm) return;
    hrefToChapterIndex.set(norm, idx);
    hrefToChapterIndex.set(norm.toLowerCase(), idx);
  };

  for (const { idref, fixed } of spine) {
    const entry = manifest.get(idref);
    if (!entry) continue;
    const fullPath = joinArchivePath(opfDir, entry.href);
    const idx = chapters.length;

    const svgPage = fixed && entry.mediaType.toLowerCase() === "image/svg+xml";
    if (!svgPage && entry.mediaType.toLowerCase().startsWith("image/")) {
      const dataUri = resolveAssetDataUri(opfDir, entry.href);
      if (!dataUri) continue;
      registerChapterPath(entry.href, idx);
      registerChapterPath(fullPath, idx);
      chapters.push({
        index: idx,
        href: fullPath,
        title: `Page ${idx + 1}`,
        html: `<figure><img src="${dataUri}" alt="Page ${idx + 1}" /></figure>`,
        plainText: "",
        cfi: `epubcfi(/6/${(idx + 1) * 2}!/4/2/1:0)`,
      });
      continue;
    }

    const xhtml = readText(fullPath);
    if (!xhtml) continue;
    const heading =
      extractFirstTagText(xhtml, "h1") ??
      extractFirstTagText(xhtml, "h2") ??
      extractFirstTagText(xhtml, "title");
    const chTitle = heading && heading.length > 0 ? heading : `Chapter ${idx + 1}`;
    const rawBody = extractBodyHtml(xhtml);
    const dir = dirnameOf(fullPath);
    const { html, missing } = inlineChapterAssets(rawBody, dir);
    const inline = (text: string, base = dir) => {
      const result = inlineChapterAssets(text, base);
      missing.push(...result.missing);
      return result.html;
    };
    const page = fixed ? fixedPage(xhtml, layout.resolution, (href) => {
      if (isExternalOrInlineUrl(href)) return null;
      const path = joinArchivePath(dir, href);
      const css = readText(path);
      if (css === null) {
        missing.push(href);
        return null;
      }
      return inline(css, dirnameOf(path));
    }, inline) : undefined;
    // Preserve the image-only rendering for SVG files with no page dimensions.
    const svgImage = svgPage && !page ? resolveAssetDataUri(opfDir, entry.href) : null;
    const plainText = svgImage ? "" : stripTagsToText(html);
    registerChapterPath(entry.href, idx);
    registerChapterPath(fullPath, idx);
    chapters.push({
      index: idx,
      href: fullPath,
      title: chTitle,
      html: svgImage ? `<figure><img src="${svgImage}" alt="Page ${idx + 1}" /></figure>` : html,
      plainText,
      cfi: `epubcfi(/6/${(idx + 1) * 2}!/4/2/1:0)`,
      ...(page ? { page } : {}),
      ...(missing.length > 0 ? { missingAssets: [...new Set(missing)] } : {}),
    });
  }

  if (chapters.length === 0) {
    if (hasDrm) {
      throw new Error("This EPUB is DRM-encrypted and cannot be opened in Prism.");
    }
    throw new Error(
      "Invalid EPUB format: no readable chapters were found in the spine. The archive may be corrupted or unsupported.",
    );
  }

  const lookupChapter = (baseDir: string, targetPath: string): number | null => {
    const candidates = [
      joinArchivePath(baseDir, targetPath),
      joinArchivePath(opfDir, targetPath),
      normalizeArchivePath(safeDecodeUri(targetPath)),
    ];
    for (const c of candidates) {
      const hit = hrefToChapterIndex.get(c) ?? hrefToChapterIndex.get(c.toLowerCase());
      if (hit !== undefined) return hit;
    }
    return null;
  };

  // Parse TOC from EPUB 3 nav.xhtml first, then fall back to EPUB 2 toc.ncx, then spine titles.
  const toc: EpubTocEntry[] = [];
  if (navHref) {
    const navFull = joinArchivePath(opfDir, navHref);
    const navDir = dirnameOf(navFull);
    const navXml = readText(navFull) ?? "";
    const tocNavMatch =
      navXml.match(/<nav\b[^>]*epub:type\s*=\s*["'][^"']*\btoc\b[^"']*["'][^>]*>([\s\S]*?)<\/nav>/i) ??
      navXml.match(/<nav\b[^>]*>([\s\S]*?)<\/nav>/i);
    const navBody = tocNavMatch?.[1] ?? navXml;
    const linkRegex = /<a\b[^>]*href\s*=\s*["']([^"']+)["'][^>]*>([\s\S]*?)<\/a>/gi;
    let linkMatch: RegExpExecArray | null;
    while ((linkMatch = linkRegex.exec(navBody)) !== null) {
      const href = linkMatch[1] ?? "";
      const linkTitle = stripTagsToText(linkMatch[2] ?? "");
      if (!linkTitle) continue;
      const { path: cleanPath, fragment } = splitHrefAndFragment(href);
      const chIdx = lookupChapter(navDir, cleanPath);
      if (chIdx === null) continue;
      toc.push({ title: linkTitle, href, chapterIndex: chIdx, fragment });
    }
  }

  if (toc.length === 0 && ncxHref) {
    const ncxFull = joinArchivePath(opfDir, ncxHref);
    const ncxDir = dirnameOf(ncxFull);
    const ncxXml = readText(ncxFull) ?? "";
    const navPointRegex =
      /<navPoint\b[^>]*>[\s\S]*?<navLabel>[\s\S]*?<text>([\s\S]*?)<\/text>[\s\S]*?<\/navLabel>[\s\S]*?<content\b[^>]*src\s*=\s*["']([^"']+)["'][^>]*\/?>/gi;
    let npMatch: RegExpExecArray | null;
    while ((npMatch = navPointRegex.exec(ncxXml)) !== null) {
      const label = stripTagsToText(npMatch[1] ?? "");
      const src = npMatch[2] ?? "";
      if (!label || !src) continue;
      const { path: cleanPath, fragment } = splitHrefAndFragment(src);
      const chIdx = lookupChapter(ncxDir, cleanPath);
      if (chIdx === null) continue;
      toc.push({ title: label, href: src, chapterIndex: chIdx, fragment });
    }
  }

  if (toc.length === 0) {
    chapters.forEach((ch) => {
      toc.push({ title: ch.title, href: ch.href, chapterIndex: ch.index, fragment: null });
    });
  } else {
    // Prefer the first TOC label for a spine chapter when the XHTML only repeated the book title.
    const firstTocTitleByChapter = new Map<number, string>();
    for (const entry of toc) {
      if (!firstTocTitleByChapter.has(entry.chapterIndex)) {
        firstTocTitleByChapter.set(entry.chapterIndex, entry.title);
      }
    }
    for (const ch of chapters) {
      const tocLabel = firstTocTitleByChapter.get(ch.index);
      if (tocLabel && (ch.title === title || ch.title === `Chapter ${ch.index + 1}`)) {
        ch.title = tocLabel;
      }
    }
  }

  return { title, author, chapters, toc };
}
