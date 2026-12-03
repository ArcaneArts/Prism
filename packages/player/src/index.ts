import type { S3DecryptionParamsDto } from "@prism/api-client";

export interface PlatformAdapter {
  readonly runtime: "web" | "desktop" | "mobile";
  getSecret(key: string): Promise<string | null>;
  setSecret(key: string, value: string): Promise<void>;
  deleteSecret(key: string): Promise<void>;
  /**
   * Resolves a direct encrypted S3 stream into a playable local URL
   * (loopback proxy on Desktop/Mobile or ServiceWorker range decryptor on Web).
   */
  resolveEncryptedStreamUrl?(
    presignedUrl: string,
    params: S3DecryptionParamsDto
  ): Promise<string>;
}

export const PRISM_CRYPT_HEADER_LEN = 64;
export const PRISM_CRYPT_TAG_LEN = 16;
export const PRISM_CRYPT_DEFAULT_CHUNK_SIZE = 65536;

export interface CiphertextRange {
  firstChunk: number;
  lastChunk: number;
  ciphertextStart: number;
  ciphertextEnd: number;
  leadingPlaintextOffset: number;
}

/**
 * Pure O(1) PrismCrypt v1 range mapping math matching crates/prism-crypto.
 */
export function mapPlaintextRangeToCiphertext(
  start: number,
  end: number,
  chunkPlaintextSize: number,
  ciphertextSize: number
): CiphertextRange {
  const stride = chunkPlaintextSize + PRISM_CRYPT_TAG_LEN;
  const firstChunk = Math.floor(start / chunkPlaintextSize);
  const lastChunk = Math.floor((end - 1) / chunkPlaintextSize);
  const ciphertextStart = PRISM_CRYPT_HEADER_LEN + firstChunk * stride;
  const ciphertextEnd = Math.min(
    ciphertextSize,
    PRISM_CRYPT_HEADER_LEN + (lastChunk + 1) * stride
  );
  const leadingPlaintextOffset = start - firstChunk * chunkPlaintextSize;
  return {
    firstChunk,
    lastChunk,
    ciphertextStart,
    ciphertextEnd,
    leadingPlaintextOffset,
  };
}
