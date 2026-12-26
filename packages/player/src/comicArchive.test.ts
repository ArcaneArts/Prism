import { describe, expect, it } from "vitest";
import { strToU8, zipSync } from "fflate";
import { PRISM_CRYPT_DEFAULT_CHUNK_SIZE, bytesToBase64, encryptAllWebCrypto } from "./prismcrypt";
import { EncryptedS3RangeReader } from "./readerTransport";
import {
  ZipComic,
  encryptedRangeSource,
  httpRangeSource,
  isComicPage,
  naturalCompare,
  readZipDirectory,
  readZipEntry,
  type RangeSource,
} from "./comicArchive";

/** Distinct pseudo-random bytes per page so a wrong entry can't pass. */
function pageBytes(seed: number, len = 3000): Uint8Array {
  const out = new Uint8Array(len);
  let x = seed * 2654435761;
  for (let i = 0; i < len; i++) {
    x = (x * 1103515245 + 12345) >>> 0;
    out[i] = x >>> 24;
  }
  return out;
}

function memorySource(bytes: Uint8Array): RangeSource & { reads: [number, number][] } {
  const reads: [number, number][] = [];
  return {
    length: bytes.length,
    reads,
    async readRange(b, e) {
      reads.push([b, e]);
      return bytes.slice(b, e);
    },
  };
}

// Stored and deflated pages, out of order, with a resource fork and a non-image to skip.
const PAGES: Record<string, Uint8Array> = {};
for (let i = 1; i <= 12; i++) PAGES[`p${i}.png`] = pageBytes(i);
const zip = zipSync({
  "ComicInfo.xml": strToU8("<ComicInfo><Series>Test</Series></ComicInfo>"),
  "__MACOSX/._p1.png": strToU8("junk"),
  ...Object.fromEntries(
    Object.entries(PAGES)
      .reverse()
      .map(([name, data], i) => [name, [data, { level: i % 2 === 0 ? 0 : 6 }] as const])
  ),
});

describe("comic archives", () => {
  it("orders pages naturally and skips resource forks", () => {
    expect(["p10.png", "p2.png", "P1.png"].sort(naturalCompare)).toEqual(["P1.png", "p2.png", "p10.png"]);
    expect(isComicPage("__MACOSX/._p1.png")).toBe(false);
    expect(isComicPage(".hidden.jpg")).toBe(false);
    expect(isComicPage("ch1/Page 01.JPG")).toBe(true);
    expect(isComicPage("ComicInfo.xml")).toBe(false);
  });

  it("reads the central directory and any page with a few ranged reads", async () => {
    const src = memorySource(zip);
    const entries = await readZipDirectory(src);
    expect(entries.map((e) => e.name)).toContain("p12.png");
    expect(src.reads.length).toBe(2);
    const p7 = entries.find((e) => e.name === "p7.png")!;
    const before = src.reads.length;
    expect(await readZipEntry(src, p7)).toEqual(PAGES["p7.png"]);
    expect(src.reads.length - before).toBe(2);
    const read = src.reads.slice(before).reduce((n, [b, e]) => n + (e - b), 0);
    expect(read).toBeLessThan(zip.length / 4);
  });

  it("opens in the worker's page order and caches decoded pages", async () => {
    const src = memorySource(zip);
    const order = Array.from({ length: 12 }, (_, i) => `p${i + 1}.png`);
    const comic = await ZipComic.open(src, order);
    expect(comic.pages.map((p) => p.name)).toEqual(order);
    const blob = await comic.page(9);
    expect(blob.type).toBe("image/png");
    expect(new Uint8Array(await blob.arrayBuffer())).toEqual(PAGES["p10.png"]);
    const reads = src.reads.length;
    await comic.page(9);
    expect(src.reads.length).toBe(reads);
    await expect(comic.page(12)).rejects.toThrow();
    // Without an order it finds and sorts the pages itself.
    const self = await ZipComic.open(memorySource(zip));
    expect(self.pages.map((p) => p.name)).toEqual(order);
  });

  it("reads pages from an encrypted S3 object without fetching the whole file", async () => {
    const key = bytesToBase64(new Uint8Array(32).fill(7));
    const salt = bytesToBase64(new Uint8Array(32).fill(9));
    const chunk = 4096;
    const ciphertext = await encryptAllWebCrypto(key, salt, chunk, zip);
    const fetchRange: typeof fetch = async (_u, init) => {
      const m = new Headers(init?.headers).get("Range")!.match(/bytes=(\d+)-(\d+)/)!;
      return new Response(ciphertext.slice(Number(m[1]), Number(m[2]) + 1), { status: 206 });
    };
    const reader = new EncryptedS3RangeReader(
      "http://minio.local/comics/x.prismenc",
      {
        source_object_id: "01900000-0000-7000-8000-000000000002",
        cipher_suite: "aes256_gcm_v1",
        chunk_size_bytes: chunk,
        plaintext_size_bytes: zip.length,
        ciphertext_size_bytes: ciphertext.length,
        file_salt_b64: salt,
        file_key_b64: key,
      },
      fetchRange
    );
    const comic = await ZipComic.open(encryptedRangeSource(reader));
    const p3 = new Uint8Array(await (await comic.page(2)).arrayBuffer());
    expect(p3).toEqual(PAGES["p3.png"]);
    expect(reader.fetchedBytesTotal).toBeLessThan(ciphertext.length);
    expect(PRISM_CRYPT_DEFAULT_CHUNK_SIZE).toBeGreaterThan(chunk);
  });

  it("reports a range that ends early instead of parsing it", async () => {
    const file = Uint8Array.of(1, 2, 3, 4);
    let short = false;
    const src = await httpRangeSource("comic", {}, async (_, init) => {
      const [from, to] = new Headers(init?.headers).get("Range")!.slice(6).split("-").map(Number) as [number, number];
      return new Response(file.slice(from, short ? to : to + 1), {
        status: 206, headers: { "Content-Range": `bytes ${from}-${to}/4` },
      });
    });
    expect([...(await src.readRange(1, 4))]).toEqual([2, 3, 4]);
    short = true;
    await expect(src.readRange(1, 4)).rejects.toThrow("ended early");
  });

  it.each(["hidden", "ignored"])("learns the size when Range is %s", async (range) => {
    const requested: (string | null)[] = [];
    const src = await httpRangeSource("http://worker/book.pdf", {}, async (_, init) => {
      const asked = new Headers(init?.headers).get("Range");
      requested.push(asked);
      if (!asked || range === "ignored") return new Response(zip, { headers: { "Content-Length": String(zip.length) } });
      const [from, to] = asked.slice(6).split("-").map(Number) as [number, number];
      const part = zip.slice(from, to + 1);
      return new Response(part, { status: 206, headers: { "Content-Length": String(part.length) } });
    });
    expect(src.length).toBe(zip.length);
    expect(requested).toEqual(range === "hidden" ? ["bytes=0-0", null] : ["bytes=0-0"]);
    expect(await src.readRange(3, 9)).toEqual(zip.slice(3, 9));
  });

  it("learns the size from Content-Range for worker streams", async () => {
    const fetchImpl: typeof fetch = async (_u, init) => {
      const h = new Headers(init?.headers);
      expect(h.get("Authorization")).toBe("Bearer t");
      const m = h.get("Range")!.match(/bytes=(\d+)-(\d+)/)!;
      const [b, e] = [Number(m[1]), Number(m[2])];
      return new Response(zip.slice(b, e + 1), {
        status: 206,
        headers: { "Content-Range": `bytes ${b}-${e}/${zip.length}` },
      });
    };
    const src = await httpRangeSource("http://worker/api/v1/stream/f", { Authorization: "Bearer t" }, fetchImpl);
    expect(src.length).toBe(zip.length);
    const comic = await ZipComic.open(src);
    expect(new Uint8Array(await (await comic.page(0)).arrayBuffer())).toEqual(PAGES["p1.png"]);
  });
});
