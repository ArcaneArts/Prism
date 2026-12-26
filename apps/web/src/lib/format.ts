const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** 27.7 KB, 1.4 GB. */
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${unit === 0 ? value : value.toFixed(1)} ${UNITS[unit]}`;
}

/** What a server is called, or its address if it was saved without a name. */
export function serverLabel({ serverName, serverUrl }: { serverName?: string; serverUrl: string }): string {
  return serverName || (URL.canParse(serverUrl) ? new URL(serverUrl).host : serverUrl);
}
