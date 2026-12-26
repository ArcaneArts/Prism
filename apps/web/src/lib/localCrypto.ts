/** Browsers offer WebCrypto only on secure pages. A worker opened at a plain http:// LAN address isn't one. */
export function canEncrypt(): boolean {
  const subtle: SubtleCrypto | undefined = crypto.subtle;
  return subtle !== undefined;
}

/** Whether this client can read encrypted files straight from S3. Otherwise the worker has to decrypt them. */
export function canDecrypt(): boolean {
  return window.__PRISM_PLATFORM__?.resolveEncryptedStreamUrl !== undefined || canEncrypt();
}
