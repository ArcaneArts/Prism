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

  it("inlines embedded images, resolves EPUB 2 NCX fragments, and reports missing assets", () => {
    const tinyPng = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const epubBytes = zipSync({
      "META-INF/container.xml": strToU8(
        `<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>`,
      ),
      "OEBPS/content.opf": strToU8(`
        <package><metadata><dc:title>Book Title</dc:title></metadata>
        <manifest>
          <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
          <item id="cover" href="Text/cover.xhtml" media-type="application/xhtml+xml"/>
          <item id="part1" href="Text/part1.xhtml" media-type="application/xhtml+xml"/>
          <item id="img1" href="Images/cover art.png" media-type="image/png"/>
        </manifest>
        <spine toc="ncx"><itemref idref="cover"/><itemref idref="part1"/></spine></package>
      `),
      "OEBPS/toc.ncx": strToU8(`
        <ncx><navMap>
          <navPoint id="n1"><navLabel><text>Cover</text></navLabel><content src="Text/cover.xhtml"/></navPoint>
          <navPoint id="n2"><navLabel><text>Chapter One</text></navLabel><content src="Text/part1.xhtml#ch1"/></navPoint>
          <navPoint id="n3"><navLabel><text>Sarita</text></navLabel><content src="Text/part1.xhtml#sarita"/></navPoint>
        </navMap></ncx>
      `),
      "OEBPS/Images/cover art.png": tinyPng,
      "OEBPS/Text/cover.xhtml": strToU8(
        `<html><body><svg viewBox="0 0 100 100"><image xlink:href="../Images/cover%20art.png" href="../Images/cover%20art.png"/></svg></body></html>`,
      ),
      "OEBPS/Text/part1.xhtml": strToU8(
        `<html><body><h1 id="ch1">Chapter One</h1><p>Opening</p><h2 id="sarita">Sarita</h2><img src="../Images/missing.jpg"/></body></html>`,
      ),
    });

    const parsed = parseEpubArchive(epubBytes);
    expect(parsed.chapters).toHaveLength(2);
    expect(parsed.chapters[0]?.html).toContain("data:image/png;base64,");
    expect(parsed.chapters[0]?.html).not.toContain("cover%20art.png");
    expect(parsed.chapters[1]?.missingAssets).toEqual(["../Images/missing.jpg"]);
    expect(parsed.toc).toEqual([
      { title: "Cover", href: "Text/cover.xhtml", chapterIndex: 0, fragment: null },
      { title: "Chapter One", href: "Text/part1.xhtml#ch1", chapterIndex: 1, fragment: "ch1" },
      { title: "Sarita", href: "Text/part1.xhtml#sarita", chapterIndex: 1, fragment: "sarita" },
    ]);
  });

  it("uses spine overrides, viewport dimensions and stylesheet-relative assets only for fixed pages", () => {
    const page = strToU8(`<html><head><meta content="height=720, width=1080" name="viewport"/>
      <link rel="stylesheet" href="../css/chart.css"/><style>p { top: 30px }</style></head>
      <body class="chart"><p>Port</p></body></html>`);
    const book = parseEpubArchive(zipSync({
      "content.opf": strToU8(`<package><metadata><meta property="rendition:layout">pre-paginated</meta></metadata>
        <manifest><item id="a" href="text/a.xhtml"/><item id="b" href="b.xhtml"/></manifest>
        <spine><itemref idref="a"/><itemref idref="a" properties="spread-left rendition:layout-reflowable"/>
        <itemref idref="b"/></spine></package>`),
      "text/a.xhtml": page,
      "b.xhtml": strToU8('<html><head><meta name="viewport" content="width=0,height=800"/></head><body>Text</body></html>'),
      "css/chart.css": strToU8("body { background:url(../sea.png) }"),
      "sea.png": new Uint8Array([1, 2, 3]),
    }));
    expect(book.chapters[0]?.page).toEqual({
      width: 1080, height: 720, body: { class: "chart" },
      styles: ['body { background:url("data:image/png;base64,AQID") }', "p { top: 30px }"],
    });
    expect(book.chapters.map(ch => ch.plainText)).toEqual(["Port", "Port", "Text"]);
    expect(book.chapters[1]?.page).toBeUndefined();
    expect(book.chapters[2]?.page).toBeUndefined();
  });

  it("supports legacy EPUB 2 resolution and individual SVG pages in a reflowable book", () => {
    const book = (meta: string) => parseEpubArchive(zipSync({
      "content.opf": strToU8(`<package><metadata>${meta}</metadata>
        <manifest><item id="a" href="a.xhtml"/><item id="b" href="b.svg" media-type="image/svg+xml"/></manifest>
        <spine><itemref idref="a"/><itemref idref="b" properties="rendition:layout-pre-paginated"/></spine></package>`),
      "a.xhtml": strToU8("<body>Opening</body>"),
      "b.svg": strToU8('<svg viewBox="0 0 500 800"><text>Page two</text></svg>'),
    }));
    expect(book('<meta name="fixed-layout" content="true"/><meta name="original-resolution" content="600x900"/>')
      .chapters[0]?.page).toMatchObject({ width: 600, height: 900 });
    const mixed = book("");
    expect(mixed.chapters[0]?.page).toBeUndefined();
    expect(mixed.chapters[1]?.page).toMatchObject({ width: 500, height: 800 });
    expect(mixed.chapters[1]?.plainText).toBe("Page two");
  });

  it("throws informative errors for corrupt, missing-OPF, and DRM-encrypted EPUBs", () => {
    expect(() => parseEpubArchive(new Uint8Array([1, 2, 3, 4]))).toThrow(/valid ZIP\/EPUB/i);

    const noOpf = zipSync({ "hello.txt": strToU8("hi") });
    expect(() => parseEpubArchive(noOpf)).toThrow(/container\.xml/i);

    const drm = zipSync({
      "META-INF/container.xml": strToU8(
        `<container><rootfiles><rootfile full-path="content.opf"/></rootfiles></container>`,
      ),
      "META-INF/encryption.xml": strToU8(
        `<encryption><EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>`,
      ),
      "content.opf": strToU8(`<package><manifest/><spine/></package>`),
    });
    expect(() => parseEpubArchive(drm)).toThrow(/DRM/i);
  });
});
