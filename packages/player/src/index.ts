import type { S3DecryptionParamsDto } from "@prism/api-client";

export * from "./audioQueue";
export * from "./prismcrypt";
export * from "./readerTransport";

export interface PlatformAdapter {
  readonly runtime: "web" | "desktop" | "mobile";
  getSecret(key: string): Promise<string | null>;
  setSecret(key: string, value: string): Promise<void>;
  deleteSecret(key: string): Promise<void>;
  resolveEncryptedStreamUrl?(
    presignedUrl: string,
    params: S3DecryptionParamsDto,
    mimeType?: string
  ): Promise<string>;
  downloadOfflineDecrypted?(
    presignedUrl: string,
    params: S3DecryptionParamsDto
  ): Promise<string>;
  pickLocalFolder?(): Promise<string | null>;
  updateNowPlaying?(
    title: string,
    artist: string | null,
    playing: boolean
  ): Promise<void>;
}

const KEY_CACHE_PREFIX = "prism_file_key:";

export function cacheFileDecryptionKey(
  workerId: string,
  params: S3DecryptionParamsDto
): void {
  try {
    localStorage.setItem(
      `${KEY_CACHE_PREFIX}${workerId}:${params.source_object_id}`,
      JSON.stringify(params)
    );
  } catch {
    // ignore quota errors
  }
}

export function clearCachedFileKeys(): void {
  try {
    const toRemove: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(KEY_CACHE_PREFIX)) toRemove.push(k);
    }
    toRemove.forEach((k) => localStorage.removeItem(k));
  } catch {
    // ignore
  }
}
