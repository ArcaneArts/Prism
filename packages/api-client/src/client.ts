import type { components } from "./generated";

export type Schemas = components["schemas"];
export type ServerInfoResponse = Schemas["ServerInfoResponse"];
export type AuthResponse = Schemas["AuthResponse"];
export type LoginRequest = Schemas["LoginRequest"];
export type BootstrapRequest = Schemas["BootstrapRequest"];
export type UserDto = Schemas["UserDto"];
export type LibraryDto = Schemas["LibraryDto"];
export type SourceDto = Schemas["SourceDto"];
export type StorageConnectionDto = Schemas["StorageConnectionDto"];
export type WatchHomeResponse = Schemas["WatchHomeResponse"];
export type MediaItemSummaryDto = Schemas["MediaItemSummaryDto"];
export type MediaItemDetailDto = Schemas["MediaItemDetailDto"];
export type PendingObjectDto = Schemas["PendingObjectDto"];
export type IdentifyProbeRequest = Schemas["IdentifyProbeRequest"];
export type IdentifyProbeResponse = Schemas["IdentifyProbeResponse"];
export type IdentifyCandidateDto = Schemas["IdentifyCandidateDto"];
export type IdentifyItemRequest = Schemas["IdentifyItemRequest"];
export type PlaybackSessionResponse = Schemas["PlaybackSessionResponse"];
export type CreatePlaybackSessionRequest = Schemas["CreatePlaybackSessionRequest"];
export type S3DecryptionParamsDto = Schemas["S3DecryptionParamsDto"];
export type UploadSessionResponse = Schemas["UploadSessionResponse"];
export type CreateUploadRequest = Schemas["CreateUploadRequest"];
export type PresignUploadPartResponse = Schemas["PresignUploadPartResponse"];
export type CompleteUploadRequest = Schemas["CompleteUploadRequest"];
export type ServerEvent = Schemas["ServerEvent"];

export interface PrismClientConfig {
  baseUrl: string;
  relayUrl?: string;
  relayLinkageKeyId?: string;
  relayLinkageKey?: string;
  getAccessToken?: () => string | null;
  onUnauthorized?: () => Promise<string | null>;
}

export class PrismApiError extends Error {
  constructor(
    public readonly status: number,
    public readonly code: string,
    message: string
  ) {
    super(message);
    this.name = "PrismApiError";
  }
}

export class PrismClient {
  private activeBaseUrl: string;

  constructor(private readonly config: PrismClientConfig) {
    this.activeBaseUrl = config.baseUrl.replace(/\/+$/, "");
  }

  get baseUrl(): string {
    return this.activeBaseUrl;
  }

  setBaseUrl(url: string): void {
    this.activeBaseUrl = url.replace(/\/+$/, "");
  }

  async request<T>(
    method: string,
    path: string,
    body?: unknown,
    retryOnAuth = true
  ): Promise<T> {
    const headers: Record<string, string> = {};
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
    }
    const token = this.config.getAccessToken?.();
    if (token) {
      headers["Authorization"] = `Bearer ${token}`;
    }

    const res = await fetch(`${this.activeBaseUrl}${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });

    if (res.status === 401 && retryOnAuth && this.config.onUnauthorized) {
      const refreshed = await this.config.onUnauthorized();
      if (refreshed) {
        return this.request<T>(method, path, body, false);
      }
    }

    if (!res.ok) {
      let code = "http_error";
      let message = `Request failed with status ${res.status}`;
      try {
        const err = (await res.json()) as { code?: string; message?: string };
        if (err.code) code = err.code;
        if (err.message) message = err.message;
      } catch {
        // ignore JSON parse failure
      }
      throw new PrismApiError(res.status, code, message);
    }

    if (res.status === 204) {
      return undefined as T;
    }

    return (await res.json()) as T;
  }

  getInfo(): Promise<ServerInfoResponse> {
    return this.request("GET", "/api/v1/info");
  }

  bootstrap(req: BootstrapRequest): Promise<AuthResponse> {
    return this.request("POST", "/api/v1/auth/bootstrap", req);
  }

  login(req: LoginRequest): Promise<AuthResponse> {
    return this.request("POST", "/api/v1/auth/login", req);
  }

  getWatchHome(libraryId?: string): Promise<WatchHomeResponse> {
    const qs = libraryId ? `?library_id=${encodeURIComponent(libraryId)}` : "";
    return this.request("GET", `/api/v1/watch/home${qs}`);
  }

  getPending(): Promise<PendingObjectDto[]> {
    return this.request("GET", "/api/v1/pending");
  }

  getLibraries(): Promise<LibraryDto[]> {
    return this.request("GET", "/api/v1/libraries");
  }

  getItemDetail(itemId: string): Promise<MediaItemDetailDto> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}`);
  }

  identifyProbe(req: IdentifyProbeRequest): Promise<IdentifyProbeResponse> {
    return this.request("POST", "/api/v1/identify/probe", req);
  }

  identifySearch(
    kind: string,
    query: string
  ): Promise<IdentifyCandidateDto[]> {
    return this.request(
      "GET",
      `/api/v1/identify/search?kind=${encodeURIComponent(kind)}&q=${encodeURIComponent(query)}`
    );
  }

  createPlaybackSession(
    req: CreatePlaybackSessionRequest
  ): Promise<PlaybackSessionResponse> {
    return this.request("POST", "/api/v1/playback/session", req);
  }
}
