import { describe, expect, it } from "vitest";
import {
  bytesToBase64,
  ciphertextSizeForPlaintext,
  decryptAllWebCrypto,
  encryptAllWebCrypto,
  mapPlaintextRangeToCiphertext,
} from "./prismcrypt";

describe("PrismCrypt v1 WebCrypto AES-256-GCM", () => {
  it("encrypts and decrypts boundary sizes accurately", async () => {
    const key = new Uint8Array(32).fill(7);
    const salt = new Uint8Array(32).fill(11);
    const keyB64 = bytesToBase64(key);
    const saltB64 = bytesToBase64(salt);

    for (const size of [0, 1, 16, 1023, 1024, 1025, 3500]) {
      const plain = new Uint8Array(size);
      for (let i = 0; i < size; i++) plain[i] = (i * 29 + 3) % 251;

      const ct = await encryptAllWebCrypto(keyB64, saltB64, 1024, plain);
      expect(ct.length).toBe(ciphertextSizeForPlaintext(size, 1024));

      const dec = await decryptAllWebCrypto(
        {
          file_key_b64: keyB64,
          file_salt_b64: saltB64,
          chunk_size_bytes: 1024,
        },
        ct
      );
      expect(dec).toEqual(plain);
    }
  });

  it("rejects tampered ciphertext", async () => {
    const keyB64 = bytesToBase64(new Uint8Array(32).fill(5));
    const saltB64 = bytesToBase64(new Uint8Array(32).fill(9));
    const plain = new TextEncoder().encode("Prism encrypted S3 stream payload");
    const ct = await encryptAllWebCrypto(keyB64, saltB64, 65536, plain);
    const last = ct.length - 1;
    ct[last] = (ct[last] ?? 0) ^ 0xff;
    await expect(
      decryptAllWebCrypto(
        { file_key_b64: keyB64, file_salt_b64: saltB64, chunk_size_bytes: 65536 },
        ct
      )
    ).rejects.toThrow();
  });

  it("maps plaintext byte ranges to exact chunk-aligned ciphertext ranges", () => {
    const ctLen = ciphertextSizeForPlaintext(200_000, 65536);
    const plan = mapPlaintextRangeToCiphertext(70_000, 140_000, 65536, ctLen);
    expect(plan.firstChunk).toBe(1);
    expect(plan.lastChunk).toBe(2);
    expect(plan.leadingPlaintextOffset).toBe(70_000 - 65536);
    expect(plan.expectedPlaintextLen).toBe(70_000);
  });
});
