import { describe, expect, it } from "vitest";
import { linkNeedsRenewal, msUntilRenewal, renewAt, renewMarginMs, renewingFetch } from "./linkRenewal";

const at = (ms: number) => new Date(ms).toISOString();

describe("renewMarginMs", () => {
  it("is a tenth of the lifetime, within 3 s and 5 min", () => {
    expect(renewMarginMs(2 * 3600_000)).toBe(5 * 60_000);
    expect(renewMarginMs(20_000)).toBe(3_000);
    expect(renewMarginMs(60_000)).toBe(6_000);
    expect(renewMarginMs(0)).toBe(3_000);
  });
});

describe("renewal timing", () => {
  const issuedAt = 1_000_000;

  it("renews a two-hour link five minutes early", () => {
    const link = { expiresAt: at(issuedAt + 7200_000), issuedAt };
    expect(renewAt(link)).toBe(issuedAt + 7200_000 - 300_000);
    expect(msUntilRenewal(link, issuedAt)).toBe(6900_000);
    expect(linkNeedsRenewal(link, issuedAt + 6899_999)).toBe(false);
    expect(linkNeedsRenewal(link, issuedAt + 6900_000)).toBe(true);
  });

  it("renews a short link a few seconds early, and at once when it's due", () => {
    const link = { expiresAt: at(issuedAt + 20_000), issuedAt };
    expect(msUntilRenewal(link, issuedAt)).toBe(17_000);
    expect(msUntilRenewal(link, issuedAt + 25_000)).toBe(0);
    // After a long pause the link has run out: renew before playing on.
    expect(linkNeedsRenewal(link, issuedAt + 3600_000)).toBe(true);
  });

  it("never renews a link that doesn't expire", () => {
    for (const expiresAt of [null, undefined, "not a date"]) {
      const link = { expiresAt, issuedAt };
      expect(renewAt(link)).toBeNull();
      expect(msUntilRenewal(link, issuedAt)).toBeNull();
      expect(linkNeedsRenewal(link, issuedAt + 1e9)).toBe(false);
    }
  });
});

describe("renewingFetch", () => {
  /** A fake S3: links signed `v1`, `v2`… stop working at their expiry. */
  function setup(lifetimeMs = 20_000, firstWorksMs = lifetimeMs) {
    let clock = 1_000_000;
    let version = 1;
    const expiries = new Map<string, number>([["s3://file?v1", clock + firstWorksMs]]);
    const hits: string[] = [];
    const fetchImpl = (async (input: RequestInfo | URL) => {
      const url = String(input);
      hits.push(url);
      const expiry = expiries.get(url);
      return new Response("bytes", { status: expiry === undefined ? 200 : clock < expiry ? 206 : 403 });
    }) as typeof fetch;
    let renewals = 0;
    const renew = async () => {
      renewals += 1;
      version += 1;
      const url = `s3://file?v${version}`;
      expiries.set(url, clock + lifetimeMs);
      return { stream_url: url, expires_at: at(clock + lifetimeMs) };
    };
    const f = renewingFetch("s3://file?v1", at(clock + lifetimeMs), renew, fetchImpl, () => clock);
    return {
      f,
      hits,
      renewals: () => renewals,
      tick: (ms: number) => {
        clock += ms;
      },
    };
  }

  it("reads the first link while it's fresh", async () => {
    const s = setup();
    expect((await s.f("s3://file?v1")).status).toBe(206);
    expect(s.renewals()).toBe(0);
  });

  it("renews a link that's due before reading, and keeps reading the new one", async () => {
    const s = setup();
    s.tick(18_000); // within the 3 s head start of a 20 s link
    expect((await s.f("s3://file?v1")).status).toBe(206);
    expect(s.hits).toEqual(["s3://file?v2"]);
    s.tick(5_000);
    expect((await s.f("s3://file?v1")).status).toBe(206);
    expect(s.renewals()).toBe(1);
  });

  it("renews and retries a read the link refused before it was due here", async () => {
    // S3's clock runs ahead of this device's: the link stops working before it looks due.
    const s = setup(20_000, 5_000);
    s.tick(10_000);
    expect((await s.f("s3://file?v1")).status).toBe(206);
    expect(s.hits).toEqual(["s3://file?v1", "s3://file?v2"]);
    expect(s.renewals()).toBe(1);
  });

  it("passes other URLs through untouched", async () => {
    const s = setup();
    expect((await s.f("https://elsewhere/x")).status).toBe(200);
    expect(s.hits).toEqual(["https://elsewhere/x"]);
  });

  it("does not use the old URL after a renewal denial", async () => {
    let reads = 0;
    const get = renewingFetch("original", at(100), async () => { throw new Error("access revoked"); }, async () => {
      reads++;
      return new Response("stale");
    });
    await expect(get("original")).rejects.toThrow("access revoked");
    expect(reads).toBe(0);
  });

  it("does not start another storage request when closed during renewal", async () => {
    const stop = new AbortController();
    let reads = 0;
    const get = renewingFetch("original", at(100), async () => {
      stop.abort();
      return { stream_url: "fresh", expires_at: at(Date.now() + 60000) };
    }, async () => {
      reads++;
      return new Response("bytes");
    });
    await expect(get("original", { signal: stop.signal })).rejects.toMatchObject({ name: "AbortError" });
    expect(reads).toBe(0);
  });
});
