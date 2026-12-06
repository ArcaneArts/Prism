import { unzipSync, strFromU8 } from "fflate";
import type { S3DecryptionParamsDto } from "@prism/api-client";
import {
  PRISM_CRYPT_HEADER_LEN,
  PRISM_CRYPT_TAG_LEN,
  base64ToBytes,
  buildPrismCryptHeader,
  mapPlaintextRangeToCiphertext,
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
   * `maxCachedChunks` bounds the decrypted chunks kept in memory (oldest first out, never the
   * ones the current read needs). Unbounded by default, which suits books; a streaming movie
   * sets it.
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

  async readRange(begin: number, end: number): Promise<Uint8Array> {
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

    // Check whether every needed chunk is already cached in memory
    let missingFirst: number | null = null;
    let missingLast = -1;
    for (let idx = plan.firstChunk; idx <= plan.lastChunk; idx++) {
      if (!this.chunkCache.has(idx)) {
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
      const res = await this.fetchImpl(this.presignedUrl, {
        headers: {
          Range: `bytes=${fetchStart}-${fetchEndExclusive - 1}`,
        },
      });
      if (!res.ok) {
        throw new Error(`Direct S3 range fetch failed (${res.status})`);
      }
      const ctSlice = new Uint8Array(await res.arrayBuffer());
      this.fetchedBytesTotal += ctSlice.length;
      this.fetchCount += 1;

      const [aesKey, header] = await Promise.all([
        this.getAesKey(),
        this.getHeader(),
      ]);

      let cursor = 0;
      for (let idx = missingFirst; idx <= missingLast; idx++) {
        const isFinal = idx + 1 === plan.totalChunks;
        const remaining = ctSlice.length - cursor;
        const ctLen = isFinal ? remaining : Math.min(stride, remaining);
        const chunkCt = ctSlice.slice(cursor, cursor + ctLen);
        cursor += ctLen;

        if (!this.chunkCache.has(idx)) {
          const nonce = await deriveChunkNonce(this.saltBytes, idx);
          const aad = buildChunkAad(header, idx, isFinal);
          const plainBuf = await crypto.subtle.decrypt(
            { name: "AES-GCM", iv: nonce, additionalData: aad },
            aesKey,
            chunkCt
          );
          this.chunkCache.set(idx, new Uint8Array(plainBuf));
        }
      }
    }

    const out = new Uint8Array(plan.expectedPlaintextLen);
    let writePos = 0;
    for (let idx = plan.firstChunk; idx <= plan.lastChunk; idx++) {
      const plainChunk = this.chunkCache.get(idx);
      if (!plainChunk) {
        throw new Error(`Missing decrypted chunk ${idx}`);
      }
      const sliceStart = idx === plan.firstChunk ? plan.leadingPlaintextOffset : 0;
      const remainingToWrite = plan.expectedPlaintextLen - writePos;
      const sliceEnd = Math.min(plainChunk.length, sliceStart + remainingToWrite);
      out.set(plainChunk.subarray(sliceStart, sliceEnd), writePos);
      writePos += sliceEnd - sliceStart;
    }

    this.evict(plan.firstChunk, plan.lastChunk);
    return out;
  }

  /** Number of decrypted chunks held in memory. */
  get cachedChunks(): number {
    return this.chunkCache.size;
  }

  private evict(keepFirst: number, keepLast: number): void {
    const max = this.options.maxCachedChunks;
    if (max === undefined) return;
    for (const idx of this.chunkCache.keys()) {
      if (this.chunkCache.size <= max) break;
      if (idx >= keepFirst && idx <= keepLast) continue;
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
}

export interface EpubTocEntry {
  title: string;
  href: string;
  chapterIndex: number;
}

export interface ParsedEpubBook {
  title: string;
  author: string | null;
  chapters: EpubChapter[];
  toc: EpubTocEntry[];
}

function joinArchivePath(baseDir: string, href: string): string {
  const cleanHref = href.split("#")[0]?.replace(/^\/+/, "") ?? "";
  if (!baseDir) return cleanHref;
  const parts = `${baseDir}/${cleanHref}`.split("/");
  const resolved: string[] = [];
  for (const p of parts) {
    if (!p || p === ".") continue;
    if (p === "..") resolved.pop();
    else resolved.push(p);
  }
  return resolved.join("/");
}

function stripTagsToText(html: string): string {
  return html
    .replace(/<script[\s\S]*?<\/script>/gi, " ")
    .replace(/<style[\s\S]*?<\/style>/gi, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function extractBodyHtml(xhtml: string): string {
  const match = xhtml.match(/<body[^>]*>([\s\S]*?)<\/body>/i);
  const body = match?.[1] ?? xhtml;
  // Strip any script tags for safe rendering
  return body.replace(/<script[\s\S]*?<\/script>/gi, "");
}

function extractFirstTagText(xml: string, localName: string): string | null {
  const re = new RegExp(`<(?:[\\w-]+:)?${localName}[^>]*>([\\s\\S]*?)<\\/(?:[\\w-]+:)?${localName}>`, "i");
  const m = xml.match(re);
  return m?.[1] ? stripTagsToText(m[1]) : null;
}

/**
 * Unpacks an EPUB 2/3 archive in-browser using `fflate` and extracts spine chapters,
 * safe HTML bodies, plain text for search, and TOC navigation links.
 */
export function parseEpubArchive(epubBytes: Uint8Array): ParsedEpubBook {
  const files = unzipSync(epubBytes);
  const readText = (path: string): string | null => {
    const entry = files[path];
    return entry ? strFromU8(entry) : null;
  };

  const containerXml = readText("META-INF/container.xml") ?? "";
  const rootfileMatch = containerXml.match(/full-path\s*=\s*["']([^"']+)["']/i);
  const opfPath = rootfileMatch?.[1] ?? "OEBPS/content.opf";
  const opfDir = opfPath.includes("/") ? opfPath.slice(0, opfPath.lastIndexOf("/")) : "";
  const opfXml = readText(opfPath) ?? "";

  const title = extractFirstTagText(opfXml, "title") ?? "Untitled Book";
  const author = extractFirstTagText(opfXml, "creator");

  // Parse manifest items
  const manifest = new Map<string, { href: string; mediaType: string; properties: string }>();
  const itemRegex = /<item\b([^>]+)\/?\s*>/gi;
  let itemMatch: RegExpExecArray | null;
  let navHref: string | null = null;
  while ((itemMatch = itemRegex.exec(opfXml)) !== null) {
    const attrs = itemMatch[1] ?? "";
    const id = attrs.match(/\bid\s*=\s*["']([^"']+)["']/i)?.[1];
    const href = attrs.match(/\bhref\s*=\s*["']([^"']+)["']/i)?.[1];
    const mediaType = attrs.match(/\bmedia-type\s*=\s*["']([^"']+)["']/i)?.[1] ?? "";
    const properties = attrs.match(/\bproperties\s*=\s*["']([^"']+)["']/i)?.[1] ?? "";
    if (id && href) {
      manifest.set(id, { href, mediaType, properties });
      if (properties.split(/\s+/).includes("nav")) {
        navHref = href;
      }
    }
  }

  // Parse spine order
  const spineIds: string[] = [];
  const itemrefRegex = /<itemref\b([^>]+)\/?\s*>/gi;
  let refMatch: RegExpExecArray | null;
  while ((refMatch = itemrefRegex.exec(opfXml)) !== null) {
    const idref = refMatch[1]?.match(/\bidref\s*=\s*["']([^"']+)["']/i)?.[1];
    if (idref) spineIds.push(idref);
  }

  const chapters: EpubChapter[] = [];
  const hrefToChapterIndex = new Map<string, number>();

  for (const idref of spineIds) {
    const entry = manifest.get(idref);
    if (!entry) continue;
    const fullPath = joinArchivePath(opfDir, entry.href);
    const xhtml = readText(fullPath);
    if (!xhtml) continue;
    const idx = chapters.length;
    const chTitle =
      extractFirstTagText(xhtml, "h1") ??
      extractFirstTagText(xhtml, "title") ??
      `Chapter ${idx + 1}`;
    const html = extractBodyHtml(xhtml);
    const plainText = stripTagsToText(html);
    hrefToChapterIndex.set(entry.href.split("#")[0] ?? entry.href, idx);
    hrefToChapterIndex.set(fullPath, idx);
    chapters.push({
      index: idx,
      href: entry.href,
      title: chTitle,
      html,
      plainText,
      cfi: `epubcfi(/6/${(idx + 1) * 2}!/4/2/1:0)`,
    });
  }

  // Parse TOC from nav.xhtml if present, else fall back to spine chapter titles
  const toc: EpubTocEntry[] = [];
  if (navHref) {
    const navFull = joinArchivePath(opfDir, navHref);
    const navXml = readText(navFull) ?? "";
    const linkRegex = /<a\b[^>]*href\s*=\s*["']([^"']+)["'][^>]*>([\s\S]*?)<\/a>/gi;
    let linkMatch: RegExpExecArray | null;
    while ((linkMatch = linkRegex.exec(navXml)) !== null) {
      const href = linkMatch[1] ?? "";
      const linkTitle = stripTagsToText(linkMatch[2] ?? "");
      const cleanHref = href.split("#")[0] ?? href;
      const chIdx =
        hrefToChapterIndex.get(cleanHref) ??
        hrefToChapterIndex.get(joinArchivePath(opfDir, cleanHref)) ??
        0;
      if (linkTitle) {
        toc.push({ title: linkTitle, href, chapterIndex: chIdx });
      }
    }
  }
  if (toc.length === 0) {
    chapters.forEach((ch) => {
      toc.push({ title: ch.title, href: ch.href, chapterIndex: ch.index });
    });
  }

  return { title, author, chapters, toc };
}
