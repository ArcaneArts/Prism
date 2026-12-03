import { describe, expect, it } from "vitest";
import { strToU8, zipSync } from "fflate";
import {
  PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
  bytesToBase64,
  encryptAllWebCrypto,
} from "./prismcrypt";
import { EncryptedS3RangeReader, parseEpubArchive } from "./readerTransport";

describe("EncryptedS3RangeReader & EPUB archive parser", () => {
  it("progressively fetches and decrypts ONLY requested byte ranges from encrypted S3", async () => {
    // Build a 210 KiB synthetic PDF buffer spanning 4 x 64 KiB PrismCrypt chunks
    const plaintext = new Uint8Array(210 * 1024);
    for (let i = 0; i < plaintext.length; i++) {
      plaintext[i] = (i * 41 + 7) & 0xff;
    }

    const key = new Uint8Array(32).fill(0x2a);
    const salt = new Uint8Array(32).fill(0x55);
    const keyB64 = bytesToBase64(key);
    const saltB64 = bytesToBase64(salt);
    const ciphertext = await encryptAllWebCrypto(
      keyB64,
      saltB64,
      PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
      plaintext
    );

    const rangeFetch: typeof fetch = async (_url, init) => {
      const hdrs = new Headers(init?.headers);
      const range = hdrs.get("Range") ?? "";
      const match = range.match(/bytes=(\d+)-(\d+)/);
      if (!match) return new Response(ciphertext, { status: 200 });
      const s = parseInt(match[1]!, 10);
      const e = parseInt(match[2]!, 10);
      return new Response(ciphertext.slice(s, e + 1), { status: 206 });
    };

    const reader = new EncryptedS3RangeReader(
      "http://minio.local/bucket/sample.pdf.prismenc",
      {
        source_object_id: "01900000-0000-7000-8000-000000000001",
        cipher_suite: "aes256_gcm_v1",
        chunk_size_bytes: PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
        plaintext_size_bytes: plaintext.length,
        ciphertext_size_bytes: ciphertext.length,
        file_salt_b64: saltB64,
        file_key_b64: keyB64,
      },
      rangeFetch
    );

    // 1. Read first 1024 bytes (only chunk 0 fetched — strictly < 50% of full file!)
    const head = await reader.readRange(0, 1024);
    expect(head).toEqual(plaintext.slice(0, 1024));
    expect(reader.fetchCount).toBe(1);
    expect(reader.fetchedBytesTotal).toBeLessThan(ciphertext.length / 2);

    // 2. Re-reading within chunk 0 hits memory cache (0 new S3 requests!)
    const midChunk0 = await reader.readRange(500, 1500);
    expect(midChunk0).toEqual(plaintext.slice(500, 1500));
    expect(reader.fetchCount).toBe(1);

    // 3. Cross-chunk read across boundary of chunk 1 -> chunk 2 decrypts bit-exact
    const cross = await reader.readRange(65_536 * 2 - 200, 65_536 * 2 + 250);
    expect(cross).toEqual(plaintext.slice(65_536 * 2 - 200, 65_536 * 2 + 250));
    expect(reader.fetchCount).toBe(2);

    // 4. Tail read (PDF trailer/xref at end of file)
    const tail = await reader.readRange(plaintext.length - 128, plaintext.length);
    expect(tail).toEqual(plaintext.slice(plaintext.length - 128));
  });

  it("unpacks EPUB 3 archive chapters, TOC, and plain text cleanly", () => {
    const epubBytes = zipSync({
      "META-INF/container.xml": strToU8(
        `<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>`
      ),
      "OEBPS/content.opf": strToU8(`
        <package><metadata><dc:title>Test EPUB</dc:title><dc:creator>Ada</dc:creator></metadata>
        <manifest>
          <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
          <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
          <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
        </manifest>
        <spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>
      `),
      "OEBPS/nav.xhtml": strToU8(
        `<nav><ol><li><a href="c1.xhtml">Ch One</a></li><li><a href="c2.xhtml">Ch Two</a></li></ol></nav>`
      ),
      "OEBPS/c1.xhtml": strToU8(
        `<html><body><h1>Ch One</h1><p>Hello Prism reader</p></body></html>`
      ),
      "OEBPS/c2.xhtml": strToU8(
        `<html><body><h1>Ch Two</h1><p>Encrypted direct streaming</p></body></html>`
      ),
    });

    const parsed = parseEpubArchive(epubBytes);
    expect(parsed.title).toBe("Test EPUB");
    expect(parsed.author).toBe("Ada");
    expect(parsed.chapters).toHaveLength(2);
    expect(parsed.toc).toHaveLength(2);
    expect(parsed.chapters[1]?.plainText).toContain("Encrypted direct streaming");
  });
});
