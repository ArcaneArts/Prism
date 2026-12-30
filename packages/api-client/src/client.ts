import type { components } from "./generated";

export type Schemas = components["schemas"];
export type BlockingUpload = Schemas["BlockingUpload"];
export type ServerInfoResponse = Schemas["ServerInfoResponse"];
export type AuthResponse = Schemas["AuthResponse"];
export type LoginRequest = Schemas["LoginRequest"];
export type BootstrapRequest = Schemas["BootstrapRequest"];
export type CompanionSessionRequest = Schemas["CompanionSessionRequest"];
export type UserDto = Schemas["UserDto"];
export type CreateUserRequest = Schemas["CreateUserRequest"];
export type UserLibraryPermissionDto = Schemas["UserLibraryPermissionDto"];
export type UpdateUserRequest = Schemas["UpdateUserRequest"];
export type UserWatchingDto = Schemas["UserWatchingDto"];
export type SessionDto = Schemas["SessionDto"];
export type ChangePasswordRequest = Schemas["ChangePasswordRequest"];
export type UserStatsDto = Schemas["UserStatsDto"];
export type UserActivityResponse = Schemas["UserActivityResponse"];
export type UserBriefDto = Schemas["UserBriefDto"];
export type NowPlayingDto = Schemas["NowPlayingDto"];
export type DashboardSummaryDto = Schemas["DashboardSummaryDto"];
export type TrafficPointDto = Schemas["TrafficPointDto"];
export type PlaysPointDto = Schemas["PlaysPointDto"];
export type UsageShareDto = Schemas["UsageShareDto"];
export type TopTitleDto = Schemas["TopTitleDto"];
export type DashboardPlayDto = Schemas["DashboardPlayDto"];
export type DashboardRange = "24h" | "7d" | "30d";
export type SetUserPermissionsRequest = Schemas["SetUserPermissionsRequest"];
export type LibraryDto = Schemas["LibraryDto"];
/** Catalog membership for the viewer's library picker, independent of configured content type. */
export type LibraryBrowseScope =
  | "watch" | "movies" | "shows" | "video_podcasts"
  | "listen" | "albums" | "songs" | "artists" | "genres" | "audiobooks" | "audio_podcasts"
  | "read";
export type CreateLibraryRequest = Schemas["CreateLibraryRequest"];
export type UpdateLibraryRequest = Schemas["UpdateLibraryRequest"];
export type LibraryStatsDto = Schemas["LibraryStatsDto"];
export type LibrarySourceAttachmentDto = Schemas["LibrarySourceAttachmentDto"];
export type UpdateAppearanceRequest = Schemas["UpdateAppearanceRequest"];
export type SourceDto = Schemas["SourceDto"];
export type CreateSourceRequest = Schemas["CreateSourceRequest"];
export type UpdateSourceRequest = Schemas["UpdateSourceRequest"];
export type SourceScanningDto = Schemas["SourceScanningDto"];
export type ReidentifyLibraryResponse = Schemas["ReidentifyLibraryResponse"];
export type StorageConnectionDto = Schemas["StorageConnectionDto"];
export type CreateStorageConnectionRequest = Schemas["CreateStorageConnectionRequest"];
export type StorageConnectionTestResponse = Schemas["StorageConnectionTestResponse"];
export type WatchHomeResponse = Schemas["WatchHomeResponse"];
export type MovieBrowseResponse = Schemas["MovieBrowseResponse"];
export type MoviePosterPreviewDto = Schemas["MoviePosterPreviewDto"];

/** Watch > Movies query: sort, filters and the page. */
export interface MovieBrowseParams {
  sort?: "title" | "year" | "added" | "rating" | "runtime";
  order?: "asc" | "desc";
  unwatched?: boolean;
  genre?: string | null;
  decade?: number | null;
  libraryId?: string | null;
  offset?: number;
  limit?: number;
}

/** The part of a full list to fetch: a page shorter than `limit` is the last. */
export interface ListPage {
  offset?: number;
  limit?: number;
}
export type ListenHomeResponse = Schemas["ListenHomeResponse"];
export type ReadHomeResponse = Schemas["ReadHomeResponse"];
export type ChapterDto = Schemas["ChapterDto"];
export type TocEntryDto = Schemas["TocEntryDto"];
export type EbookLocatorDto = Schemas["EbookLocatorDto"];
export type AudioTrackMetaDto = Schemas["AudioTrackMetaDto"];
export type AudiobookMetaDto = Schemas["AudiobookMetaDto"];
export type PodcastEpisodeMetaDto = Schemas["PodcastEpisodeMetaDto"];
export type EbookMetaDto = Schemas["EbookMetaDto"];
export type MediaItemSummaryDto = Schemas["MediaItemSummaryDto"];
export type MediaItemDetailDto = Schemas["MediaItemDetailDto"];
export type MissingEpisodeDto = Schemas["MissingEpisodeDto"];
export type CreditDto = Schemas["CreditDto"];
export type MediaFileDto = Schemas["MediaFileDto"];
export type AudioStreamDto = Schemas["AudioStreamDto"];
export type PendingObjectDto = Schemas["PendingObjectDto"];
export type IdentifyProbeRequest = Schemas["IdentifyProbeRequest"];
export type IdentifyProbeResponse = Schemas["IdentifyProbeResponse"];
export type IdentifyCandidateDto = Schemas["IdentifyCandidateDto"];
export type IdentifyItemRequest = Schemas["IdentifyItemRequest"];
export type UpdateItemMetadataRequest = Schemas["UpdateItemMetadataRequest"];
export type ArtworkSlot = Schemas["ArtworkSlot"];
export type ArtworkCandidateDto = Schemas["ArtworkCandidateDto"];
export type SuggestionPickDto = Schemas["SuggestionPickDto"];
export type IdentifyGroupRequest = Schemas["IdentifyGroupRequest"];
export type BulkResultDto = Schemas["BulkResultDto"];
export type PlaybackSessionResponse = Schemas["PlaybackSessionResponse"];
export type ActivePlayerDto = Schemas["ActivePlayerDto"];
export type PlayerSnapshot = Schemas["PlayerSnapshot"];
export type PlayerTransport = Schemas["PlayerTransport"];
export type PlayerAction = Schemas["PlayerAction"];
export type PlayerControls = Schemas["PlayerControls"];
export type PlayerCommand = Schemas["PlayerCommand"];
export type PlayerAcknowledgement = Schemas["PlayerAcknowledgement"];
export type ControlPlayerRequest = Schemas["ControlPlayerRequest"];
export type ReportPlayerRequest = Schemas["ReportPlayerRequest"];
export type PausedQueue = Schemas["PausedQueue"];
export type QueueMoveDto = Schemas["QueueMoveDto"];
export type FinishMoveRequest = Schemas["FinishMoveRequest"];
export type RenewedPlaybackDto = Schemas["RenewedPlaybackDto"];
export type LaunchStateDto = Schemas["LaunchStateDto"];
export type PutLaunchStateRequest = Schemas["PutLaunchStateRequest"];
export type CreatePlaybackSessionRequest = Schemas["CreatePlaybackSessionRequest"];
export type S3DecryptionParamsDto = Schemas["S3DecryptionParamsDto"];
export type ClientCapabilitiesDto = Schemas["ClientCapabilitiesDto"];
export type UploadSessionResponse = Schemas["UploadSessionResponse"];
export type UploadTargetDto = Schemas["UploadTargetDto"];
export type CreateUploadRequest = Schemas["CreateUploadRequest"];
export type PresignUploadPartResponse = Schemas["PresignUploadPartResponse"];
export type CompleteUploadRequest = Schemas["CompleteUploadRequest"];
export type ProviderSettingsDto = Schemas["ProviderSettingsDto"];
export type TranscodeSettingsDto = Schemas["TranscodeSettingsDto"];
export type TranscodeSettingsUpdate = Schemas["TranscodeSettingsUpdate"];
export type RelaySettingsDto = Schemas["RelaySettingsDto"];
export type UpdateProgressRequest = Schemas["UpdateProgressRequest"];
export type ProgressDto = Schemas["ProgressDto"];
export type JobDto = Schemas["JobDto"];
export type ActivityDto = Schemas["ActivityDto"];
export type ActivityJobDto = Schemas["ActivityJobDto"];
export type ActivityState = Schemas["ActivityState"];
export type WaitReason = Schemas["WaitReason"];
export type ServerEvent = Schemas["ServerEvent"];
export type WatchPartyRoomDto = Schemas["WatchPartyRoomDto"];
export type PlaylistDto = Schemas["PlaylistDto"];
export type PlaylistShelfDto = Schemas["PlaylistShelfDto"];
export type ArtistSummaryDto = Schemas["ArtistSummaryDto"];
export type ArtistDetailResponse = Schemas["ArtistDetailResponse"];
export type GenreSummaryDto = Schemas["GenreSummaryDto"];
/** What Listen > Browse lists in full. */
export type ListenItemKind = "album" | "track" | "audiobook" | "podcast_episode";
export type WatchItemKind = "series" | "podcast_episode";
export type BookFormat = "epub" | "pdf" | "comic";
export type PlaylistDetailResponse = Schemas["PlaylistDetailResponse"];
export type PlaylistEntryDto = Schemas["PlaylistEntryDto"];
export type CreatePlaylistRequest = Schemas["CreatePlaylistRequest"];
export type UpdatePlaylistRequest = Schemas["UpdatePlaylistRequest"];
export type SmartRuleGroup = Schemas["SmartRuleGroup"];
export type SmartRule = Schemas["SmartRule"];
export type SmartField = Schemas["SmartField"];
export type SmartOperator = Schemas["SmartOperator"];
export type SmartSort = Schemas["SmartSort"];
export type SmartPlaylistPreviewRequest = Schemas["SmartPlaylistPreviewRequest"];
export type ItemRatingDto = Schemas["ItemRatingDto"];
export type PlayHistoryEntryDto = Schemas["PlayHistoryEntryDto"];
export type ListeningStatsResponse = Schemas["ListeningStatsResponse"];
export type LoudnessDto = Schemas["LoudnessDto"];
export type PlaybackPreferencesDto = Schemas["PlaybackPreferencesDto"];
export type UserItemPrefsDto = Schemas["UserItemPrefsDto"];
export type UpdateUserItemPrefsRequest = Schemas["UpdateUserItemPrefsRequest"];
export type CreateWatchPartyRequest = Schemas["CreateWatchPartyRequest"];
export type ProfileDto = Schemas["ProfileDto"];
export type UpsertProfileRequest = Schemas["UpsertProfileRequest"];
export type SelectProfileRequest = Schemas["SelectProfileRequest"];
export type ProfileListResponse = Schemas["ProfileListResponse"];
export type EffectiveRestrictionsDto = Schemas["EffectiveRestrictionsDto"];
export type CollectionDto = Schemas["CollectionDto"];
export type CollectionDetailResponse = Schemas["CollectionDetailResponse"];
export type UpsertCollectionRequest = Schemas["UpsertCollectionRequest"];
export type UpdateCollectionRequest = Schemas["UpdateCollectionRequest"];
export type CollectionCoverDto = Schemas["CollectionCoverDto"];
export type MarkerType = Schemas["MarkerType"];
export type FeatureSettingsDto = Schemas["FeatureSettingsDto"];
export type UpdateFeatureSettingsRequest = Schemas["UpdateFeatureSettingsRequest"];
export type IdentifySuggestionDto = Schemas["IdentifySuggestionDto"];
export type IdentifySuggestionsResponse = Schemas["IdentifySuggestionsResponse"];
export type AnalyzeFingerprintsResponse = Schemas["AnalyzeFingerprintsResponse"];
export type MediaMarkerDto = Schemas["MediaMarkerDto"];
export type SetMarkerRequest = Schemas["SetMarkerRequest"];
export type MetricsSettingsDto = Schemas["MetricsSettingsDto"];
export type MetricsTokenResponse = Schemas["MetricsTokenResponse"];
export type ComicManifestResponse = Schemas["ComicManifestResponse"];
export type ComicPageDto = Schemas["ComicPageDto"];
export type OfflineRuleKind = Schemas["OfflineRuleKind"];
export type OfflineRuleDto = Schemas["OfflineRuleDto"];
export type OfflineDeviceDto = Schemas["OfflineDeviceDto"];
export type OfflineDeviceListResponse = Schemas["OfflineDeviceListResponse"];
export type UpsertOfflineDeviceRequest = Schemas["UpsertOfflineDeviceRequest"];
export type UpsertOfflineRuleRequest = Schemas["UpsertOfflineRuleRequest"];
export type OfflinePlanFileDto = Schemas["OfflinePlanFileDto"];
export type OfflinePlanResponse = Schemas["OfflinePlanResponse"];
export type OfflineDownloadRequest = Schemas["OfflineDownloadRequest"];
export type OfflineDownloadDto = Schemas["OfflineDownloadDto"];
export type CarBrowseResponse = Schemas["CarBrowseResponse"];
export type CarNodeDto = Schemas["CarNodeDto"];
export type OfflineHeldFileDto = Schemas["OfflineHeldFileDto"];
export type CastReceiver = Schemas["CastReceiver"];
export type CreateCastLinkRequest = Schemas["CreateCastLinkRequest"];
export type CastLinkResponse = Schemas["CastLinkResponse"];
export type SubtitleTrackDto = Schemas["SubtitleTrackDto"];
export type CastDirectResponse = Schemas["CastDirectResponse"];
export type CastConfigResponse = Schemas["CastConfigResponse"];
export type UpdateCastSettingsRequest = Schemas["UpdateCastSettingsRequest"];
export type DeviceCodeStartRequest = Schemas["DeviceCodeStartRequest"];
export type DeviceCodeStartResponse = Schemas["DeviceCodeStartResponse"];
export type DeviceCodePollRequest = Schemas["DeviceCodePollRequest"];
export type DeviceCodePollResponse = Schemas["DeviceCodePollResponse"];
export type DeviceCodeStatus = Schemas["DeviceCodeStatus"];
export type DeviceCodeLookupResponse = Schemas["DeviceCodeLookupResponse"];
export type DeviceCodeApproveRequest = Schemas["DeviceCodeApproveRequest"];
export type AnnotationKind = Schemas["AnnotationKind"];
export type AnnotationLocatorDto = Schemas["AnnotationLocatorDto"];
export type PdfRectDto = Schemas["PdfRectDto"];
export type AnnotationDto = Schemas["AnnotationDto"];
export type CreateAnnotationRequest = Schemas["CreateAnnotationRequest"];
export type UpdateAnnotationRequest = Schemas["UpdateAnnotationRequest"];
export type AnnotationListResponse = Schemas["AnnotationListResponse"];
export type BookshelfDto = Schemas["BookshelfDto"];
export type BookshelfDetailResponse = Schemas["BookshelfDetailResponse"];
export type GoalMetric = Schemas["GoalMetric"];
export type GoalPeriod = Schemas["GoalPeriod"];
export type ReadingGoalDto = Schemas["ReadingGoalDto"];
export type UpsertReadingGoalRequest = Schemas["UpsertReadingGoalRequest"];
export type SeriesProgressDto = Schemas["SeriesProgressDto"];
export type RecordReadingSessionRequest = Schemas["RecordReadingSessionRequest"];

/** What removing a source or library took with it. */
export interface RemovedResponse {
  items: number;
  files: number;
}

export interface PrismClientConfig {
  baseUrl: string;
  relayUrl?: string;
  relayLinkageKeyId?: string;
  relayLinkageKey?: string;
  getAccessToken?: () => string | null;
  onUnauthorized?: () => Promise<string | null>;
}

/** A list request's query: the filters that are set, then the page. */
function listQuery(filters: Record<string, string | undefined>, { offset, limit }: ListPage): URLSearchParams {
  const q = new URLSearchParams();
  for (const [name, value] of Object.entries(filters)) if (value) q.set(name, value);
  if (offset) q.set("offset", String(offset));
  if (limit) q.set("limit", String(limit));
  return q;
}

export class PrismApiError extends Error {
  constructor(
    public readonly status: number,
    public readonly code: string,
    message: string,
    public readonly blockingUpload?: BlockingUpload,
  ) {
    super(message);
    this.name = "PrismApiError";
  }
}

function isBlockingUpload(value: unknown): value is BlockingUpload {
  return typeof value === "object" && value !== null
    && "upload_id" in value && typeof value.upload_id === "string"
    && /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(value.upload_id)
    && "relative_path" in value && typeof value.relative_path === "string" && value.relative_path.trim() !== ""
    && "username" in value && typeof value.username === "string" && value.username.trim() !== ""
    && "source_name" in value && typeof value.source_name === "string" && value.source_name.trim() !== ""
    && "expires_at" in value && typeof value.expires_at === "string" && Number.isFinite(Date.parse(value.expires_at));
}

function ambiguousUploadFailure(error: unknown): boolean {
  return error instanceof TypeError || (error instanceof PrismApiError && [502, 503, 504].includes(error.status));
}

function uploadOffset(response: Response, ...expected: number[]): number {
  const value = response.headers.get("Upload-Offset");
  const offset = Number(value);
  if (!value || !/^\d+$/.test(value) || !Number.isSafeInteger(offset) || !expected.includes(offset)) {
    throw new PrismApiError(409, "upload_offset_changed", "The worker reported an unexpected upload offset.");
  }
  return offset;
}

export async function relaySigningKey(raw: string): Promise<CryptoKey> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(raw));
  return crypto.subtle.importKey("raw", digest, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
}

interface LinkedRelay {
  url: string;
  keyId: string;
  linkageKey: string | (() => Promise<CryptoKey>);
  token: string | null;
  pending: Promise<string> | null;
}

function needsRelayAuth(response: Response): boolean {
  return response.status === 403 && response.headers.get("X-Prism-Relay-Auth") === "required";
}

export class PrismClient {
  private activeBaseUrl: string;
  private relay: LinkedRelay | null = null;
  private usingRelay = false;
  private sessionLifetime = new AbortController();
  private profileLifetime = new AbortController();
  /** One refresh at a time: requests that hit 401 together wait on the same attempt. */
  private pendingReauth: Promise<string | null> | null = null;

  constructor(private readonly config: PrismClientConfig) {
    this.activeBaseUrl = config.baseUrl.replace(/\/+$/, "");
    this.setRelayConfig(config.relayUrl ?? null, config.relayLinkageKeyId ?? null, config.relayLinkageKey ?? null);
  }

  get baseUrl(): string {
    return this.usingRelay && this.relay ? this.relay.url : this.activeBaseUrl;
  }

  get isUsingRelay(): boolean {
    return this.usingRelay;
  }

  get sessionSignal(): AbortSignal {
    return this.sessionLifetime.signal;
  }

  get profileSignal(): AbortSignal {
    return this.profileLifetime.signal;
  }

  /** Retire requests and room connections when this login changes profile in any tab. */
  invalidateProfile(): void {
    const previous = this.profileLifetime;
    this.profileLifetime = new AbortController();
    previous.abort();
  }

  resetSession(): void {
    const previous = this.sessionLifetime;
    this.sessionLifetime = new AbortController();
    this.pendingReauth = null;
    this.setRelayConfig(null, null, null);
    this.invalidateProfile();
    previous.abort();
  }

  setBaseUrl(url: string): void {
    const next = url.replace(/\/+$/, "");
    if (this.activeBaseUrl !== next) {
      this.activeBaseUrl = next;
      this.resetSession();
    }
    this.usingRelay = false;
  }

  setRelayConfig(
    relayUrl: string | null,
    keyId: string | null,
    linkageKey: LinkedRelay["linkageKey"] | null
  ): void {
    this.relay = relayUrl && keyId && linkageKey
      ? { url: relayUrl.replace(/\/+$/, ""), keyId, linkageKey, token: null, pending: null }
      : null;
    this.usingRelay = false;
  }

  absoluteUrl(path: string): string {
    if (path.startsWith("http://") || path.startsWith("https://")) {
      return path;
    }
    return `${this.baseUrl}${path}`;
  }

  workerStreamUrl(
    session: Pick<PlaybackSessionResponse, "stream_url" | "session_id" | "media_file_id">,
    accessToken: string | null,
  ): string {
    const path = session.stream_url;
    if (path.startsWith(`/api/v1/stream/${session.session_id}/native/`)) {
      if (!this.relay) throw new Error("The relay connection changed. Open this item again.");
      return `${this.relay.url}${path}`;
    }
    if (path !== `/api/v1/stream/${session.media_file_id}`) throw new Error("Unexpected file link from the worker.");
    return `${this.activeBaseUrl}${path}?token=${encodeURIComponent(accessToken ?? "")}`;
  }

  /** A file URL a media element or mpv can hold for as long as it plays, whatever happens to the access token. */
  playerStreamUrl(
    session: Pick<PlaybackSessionResponse, "stream_url" | "native_stream_url" | "session_id" | "media_file_id">,
  ): string {
    const link = session.native_stream_url;
    // Relay sessions already stream from their private link, and an older worker sends none.
    if (!link || link === session.stream_url) {
      return this.workerStreamUrl(session, this.config.getAccessToken?.() ?? null);
    }
    if (!link.startsWith(`/api/v1/stream/${session.session_id}/native/`)) throw new Error("Unexpected file link from the worker.");
    return this.activeBaseUrl + link;
  }

  /** Reads a session's file from the worker. Outlives the access token the session opened with. */
  fetchWorkerFile(
    session: Pick<PlaybackSessionResponse, "stream_url" | "session_id" | "media_file_id">,
    init: RequestInit = {},
  ): Promise<Response> {
    const scope = this.profileSignal;
    return this.withFreshToken((token) => {
      scope.throwIfAborted();
      init.signal?.throwIfAborted();
      return fetch(this.workerStreamUrl(session, token ?? null), init);
    });
  }

  workerSubtitleUrl(
    sessionId: string,
    subtitle: Pick<SubtitleTrackDto, "id" | "url">,
    accessToken: string | null,
  ): string | null {
    const { url, id } = subtitle;
    const direct = `/api/v1/subtitles/${encodeURIComponent(id)}`;
    if (url === direct || url === direct + "?format=vtt") {
      const source = new URL(this.activeBaseUrl + url);
      source.searchParams.set("token", accessToken ?? "");
      return source.href;
    }
    const prefix = `/api/v1/subtitles/${encodeURIComponent(sessionId)}/native/`;
    if (!this.relay || !url.startsWith(prefix)) return null;
    const [key, file, extra] = url.slice(prefix.length).split("/");
    if (!key || !/^[A-Za-z0-9_-]+$/.test(key) || file !== encodeURIComponent(id) || extra !== undefined) return null;
    return this.relay.url + url;
  }

  /**
   * Authenticates with the optional 1:1 prism-relay using WebCrypto
   * `HMAC-SHA256(SHA-256(linkage_key), challenge_nonce)` without sending the raw linkage key.
   */
  async authenticateRelay(): Promise<string> {
    const relay = this.relay;
    if (!relay) throw new Error("Relay fallback is not configured");
    relay.pending ??= this.openRelay(relay).finally(() => { relay.pending = null; });
    return relay.pending;
  }

  private async openRelay(relay: LinkedRelay): Promise<string> {
    const session = this.sessionSignal;
    const hmacKey = typeof relay.linkageKey === "string"
      ? await relaySigningKey(relay.linkageKey)
      : await relay.linkageKey();
    session.throwIfAborted();
    const chalRes = await fetch(`${relay.url}/_relay/challenge`, { signal: session });
    if (!chalRes.ok) {
      throw new Error(`Relay challenge failed (${chalRes.status})`);
    }
    const challenge: unknown = await chalRes.json();
    if (!challenge || typeof challenge !== "object" || !("nonce_hex" in challenge) ||
        typeof challenge.nonce_hex !== "string" || !/^[\da-f]{32}$/i.test(challenge.nonce_hex)) {
      throw new Error("Invalid relay challenge");
    }
    const { nonce_hex } = challenge;
    const nonceBytes = hexToBytes(nonce_hex);
    const sigBuf = await crypto.subtle.sign(
      "HMAC",
      hmacKey,
      nonceBytes.buffer.slice(
        nonceBytes.byteOffset,
        nonceBytes.byteOffset + nonceBytes.byteLength
      ) as ArrayBuffer
    );
    const proofHex = bytesToHex(new Uint8Array(sigBuf));
    session.throwIfAborted();
    const authRes = await fetch(`${relay.url}/_relay/auth`, {
      method: "POST",
      signal: session,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        key_id: relay.keyId,
        nonce_hex,
        proof_hex: proofHex,
      }),
    });
    if (!authRes.ok) {
      throw new PrismApiError(
        authRes.status,
        "relay_auth_failed",
        `Relay authentication failed (${authRes.status})`
      );
    }
    const result: unknown = await authRes.json();
    session.throwIfAborted();
    if (!result || typeof result !== "object" || !("relay_session_token" in result) ||
        typeof result.relay_session_token !== "string" || !result.relay_session_token) {
      throw new Error("Invalid relay session");
    }
    relay.token = result.relay_session_token;
    return relay.token;
  }

  private async fetchWithDirectOrRelay(
    path: string,
    init: RequestInit,
    onDirectFailure: "relay" | "throw"
  ): Promise<Response> {
    const scope = this.profileSignal;
    const relay = this.relay;
    if (!this.usingRelay || !relay) {
      try {
        return await fetch(`${this.activeBaseUrl}${path}`, init);
      } catch (error) {
        scope.throwIfAborted();
        if (init.signal?.aborted || !relay || onDirectFailure === "throw") throw error;
      }
    }

    const send = (token: string) => {
      scope.throwIfAborted();
      init.signal?.throwIfAborted();
      if (this.relay !== relay) throw new DOMException("Relay changed", "AbortError");
      const headers = new Headers(init.headers);
      headers.set("X-Prism-Relay-Token", token);
      return fetch(`${relay.url}${path}`, { ...init, headers });
    };
    try {
      const token = relay.token ?? await this.authenticateRelay();
      let response = await send(token);
      if (needsRelayAuth(response)) {
        scope.throwIfAborted();
        init.signal?.throwIfAborted();
        if (relay.token === token) relay.token = null;
        const replacement = relay.token ?? await this.authenticateRelay();
        response = await send(replacement);
        if (needsRelayAuth(response)) {
          if (relay.token === replacement) relay.token = null;
          throw new PrismApiError(403, "relay_auth_failed", "The relay rejected this device.");
        }
      }
      if (this.relay === relay) this.usingRelay = true;
      return response;
    } catch (error) {
      if (this.relay === relay && !scope.aborted && !init.signal?.aborted) this.usingRelay = false;
      throw error;
    }
  }

  private async fetchAuthorized(
    path: string,
    init: Omit<RequestInit, "headers"> & { headers: Record<string, string> },
    retryOnAuth: boolean,
    onDirectFailure: "relay" | "throw" = ["GET", "HEAD", "PUT", "DELETE"].includes(init.method ?? "GET")
      ? "relay" : "throw",
  ): Promise<Response> {
    const scope = this.profileSignal;
    const send = async (token: string | null | undefined) => {
      scope.throwIfAborted();
      init.signal?.throwIfAborted();
      const headers = { ...init.headers };
      if (token) headers.Authorization = `Bearer ${token}`;
      const result = await this.fetchWithDirectOrRelay(path, { ...init, headers }, onDirectFailure);
      init.signal?.throwIfAborted();
      return result;
    };
    return retryOnAuth ? this.withFreshToken(send) : send(this.config.getAccessToken?.());
  }

  /** Repeats a request once after a 401, sharing one token refresh with any others in flight. */
  private async withFreshToken(send: (token: string | null | undefined) => Promise<Response>): Promise<Response> {
    const scope = this.profileSignal;
    const token = this.config.getAccessToken?.();
    const response = await send(token);
    if (response.status !== 401 || !this.config.onUnauthorized) return response;
    scope.throwIfAborted();
    const current = this.config.getAccessToken?.();
    const refreshed = current !== token ? current : await this.reauthenticate();
    return refreshed ? send(refreshed) : response;
  }

  async request<T>(
    method: string,
    path: string,
    body?: unknown,
    retryOnAuth = true,
    extra: Pick<RequestInit, "keepalive" | "signal"> & { onDirectFailure?: "relay" | "throw" } = {}
  ): Promise<T> {
    extra.signal?.throwIfAborted();
    const headers: Record<string, string> = {};
    if (this.relay && !this.usingRelay && method === "POST" && path === "/api/v1/playback/session") {
      const requestId = globalThis.crypto?.randomUUID?.();
      if (requestId) headers["X-Prism-Playback-Request"] = requestId;
    }
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
    }
    const { onDirectFailure, ...options } = extra;
    const res = await this.fetchAuthorized(path, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
      ...options,
    }, retryOnAuth, onDirectFailure);

    if (!res.ok) {
      let code = "http_error";
      let message = `Request failed with status ${res.status}`;
      let blockingUpload: BlockingUpload | undefined;
      const err: unknown = await res.json().catch(() => null);
      if (typeof err === "object" && err !== null) {
        if ("code" in err && typeof err.code === "string" && err.code) code = err.code;
        if ("message" in err && typeof err.message === "string" && err.message) message = err.message;
        if (res.status === 409 && code === "conflict" && "blocking_upload" in err && isBlockingUpload(err.blocking_upload)) {
          blockingUpload = err.blocking_upload;
        }
      }
      throw new PrismApiError(res.status, code, message, blockingUpload);
    }

    if (res.status === 204) {
      return undefined as T;
    }

    const result: T = await res.json();
    extra.signal?.throwIfAborted();
    return result;
  }

  private reauthenticate(): Promise<string | null> {
    const handler = this.config.onUnauthorized;
    if (!handler) return Promise.resolve(null);
    if (!this.pendingReauth) {
      const pending = handler().finally(() => {
        if (this.pendingReauth === pending) this.pendingReauth = null;
      });
      this.pendingReauth = pending;
    }
    return this.pendingReauth;
  }

  private async requestFile(path: string, signal?: AbortSignal, retryOnAuth = true): Promise<Response> {
    const res = await this.fetchAuthorized(path, { method: "GET", headers: {}, signal, cache: "no-store" }, retryOnAuth);
    if (!res.ok) throw new PrismApiError(res.status, "http_error", `Request failed with status ${res.status}`);
    return res;
  }

  async requestText(path: string, retryOnAuth = true): Promise<string> {
    return (await this.requestFile(path, undefined, retryOnAuth)).text();
  }

  async getTrickplay(vttId: string, spriteId: string, signal: AbortSignal) {
    const artifact = (id: string) => this.requestFile(`/api/v1/artifacts/${encodeURIComponent(id)}`, signal);
    const [vtt, sprite] = await Promise.all([
      artifact(vttId).then((response) => response.text()),
      artifact(spriteId).then((response) => response.blob()),
    ]);
    return { vtt, sprite };
  }

  relayArtworkPath(url: string): string | null {
    if (!this.relay || !url.startsWith(this.relay.url + "/api/v1/artifacts/")) return null;
    const path = url.slice(this.relay.url.length);
    return /^\/api\/v1\/artifacts\/[a-f0-9-]+$/i.test(path) ? path : null;
  }

  async loadRelayArtwork(url: string, signal: AbortSignal): Promise<Blob> {
    const path = this.relayArtworkPath(url);
    if (!path) throw new Error("The relay connection changed.");
    return this.requestBlob(path, signal);
  }

  getSubtitleVtt(fileId: string, signal: AbortSignal): Promise<Blob> {
    return this.requestBlob(`/api/v1/subtitles/${encodeURIComponent(fileId)}?format=vtt`, signal);
  }

  /** A text track inside a video file. The worker may have to read the whole file for it first. */
  getEmbeddedSubtitleVtt(mediaFileId: string, streamIndex: number, signal: AbortSignal): Promise<Blob> {
    return this.requestBlob(`/api/v1/subtitles/${encodeURIComponent(mediaFileId)}/${streamIndex}`, signal);
  }

  private async requestBlob(path: string, signal: AbortSignal): Promise<Blob> {
    const profile = this.profileSignal;
    profile.throwIfAborted();
    let response = await this.requestFile(path, signal);
    // 202: still being prepared.
    while (response.status === 202) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      profile.throwIfAborted();
      response = await this.requestFile(path, signal);
    }
    const blob = await response.blob();
    profile.throwIfAborted();
    signal.throwIfAborted();
    return blob;
  }

  // Auth & Info
  getInfo(): Promise<ServerInfoResponse> {
    return this.request("GET", "/api/v1/info");
  }
  bootstrap(req: BootstrapRequest): Promise<AuthResponse> {
    return this.request("POST", "/api/v1/auth/bootstrap", req, false, { signal: this.sessionSignal });
  }
  login(req: LoginRequest): Promise<AuthResponse> {
    return this.request("POST", "/api/v1/auth/login", req, false, { signal: this.sessionSignal });
  }
  /** Never retried on 401: a rejected refresh token means the session is over. */
  refresh(refreshToken: string): Promise<AuthResponse> {
    return this.request("POST", "/api/v1/auth/refresh", { refresh_token: refreshToken }, false);
  }
  /** A separate session for the same user and profile, kept by a native part of the app (car playback). */
  createCompanionSession(req: CompanionSessionRequest): Promise<AuthResponse> {
    return this.request("POST", "/api/v1/auth/companion", req);
  }
  logout(): Promise<void> {
    return this.request("POST", "/api/v1/auth/logout");
  }
  me(): Promise<UserDto> {
    return this.request("GET", "/api/v1/auth/me");
  }

  // Catalog, Watch, Listen & Read
  /** Bound the whole catalog read, including response parsing and waiting for a shared refresh.
   * A timed-out reader must not cancel the refresh for the rest of the app. */
  private async getCatalog<T>(path: string): Promise<T> {
    const controller = new AbortController();
    const { signal } = controller;
    const deadline = new Promise<never>((_, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason), { once: true });
    });
    const timer = setTimeout(() => controller.abort(new DOMException("Catalog request timed out", "TimeoutError")), 15_000);
    try {
      return await Promise.race([this.request<T>("GET", path, undefined, true, { signal }), deadline]);
    } finally {
      clearTimeout(timer);
    }
  }

  getWatchHome(libraryId?: string): Promise<WatchHomeResponse> {
    const qs = libraryId ? `?library_id=${encodeURIComponent(libraryId)}` : "";
    return this.getCatalog(`/api/v1/watch/home${qs}`);
  }
  getListenHome(libraryId?: string): Promise<ListenHomeResponse> {
    const qs = libraryId ? `?library_id=${encodeURIComponent(libraryId)}` : "";
    return this.request("GET", `/api/v1/listen/home${qs}`);
  }
  /** One album artist's albums (newest first) and their tracks. */
  getArtist(name: string, libraryId?: string): Promise<ArtistDetailResponse> {
    const qs = new URLSearchParams({ name });
    if (libraryId) qs.set("library_id", libraryId);
    return this.request("GET", `/api/v1/listen/artist?${qs}`);
  }
  /** Every album artist, those with the most tracks first. */
  listArtists(opts: { libraryId?: string } & ListPage = {}): Promise<ArtistSummaryDto[]> {
    return this.request("GET", `/api/v1/listen/artists?${listQuery({ library_id: opts.libraryId }, opts)}`);
  }
  /** The genres music is tagged with, the biggest first. */
  listGenres(opts: { libraryId?: string } & ListPage = {}): Promise<GenreSummaryDto[]> {
    return this.request("GET", `/api/v1/listen/genres?${listQuery({ library_id: opts.libraryId }, opts)}`);
  }
  /** Every album, song, audiobook or podcast episode, optionally of one genre. */
  listListenItems(kind: ListenItemKind, opts: { libraryId?: string; genre?: string } & ListPage = {}): Promise<MediaItemSummaryDto[]> {
    return this.request("GET", `/api/v1/listen/items?${listQuery({ kind, library_id: opts.libraryId, genre: opts.genre }, opts)}`);
  }
  /** One podcast's episodes (audio and video), newest first, grouped by show name. */
  listPodcastEpisodes(show: string, opts: { libraryId?: string } & ListPage = {}): Promise<MediaItemSummaryDto[]> {
    return this.request("GET", `/api/v1/podcasts/episodes?${listQuery({ show, library_id: opts.libraryId }, opts)}`);
  }
  /** Every show or video podcast episode, newest first. */
  listWatchItems(kind: WatchItemKind, opts: { libraryId?: string } & ListPage = {}): Promise<MediaItemSummaryDto[]> {
    return this.getCatalog(`/api/v1/watch/items?${listQuery({ kind, library_id: opts.libraryId }, opts)}`);
  }
  /** Every book, newest first, or those of one format. */
  listBooks(opts: { libraryId?: string; format?: BookFormat } & ListPage = {}): Promise<MediaItemSummaryDto[]> {
    return this.request("GET", `/api/v1/read/items?${listQuery({ library_id: opts.libraryId, format: opts.format }, opts)}`);
  }
  getReadHome(libraryId?: string): Promise<ReadHomeResponse> {
    const qs = libraryId ? `?library_id=${encodeURIComponent(libraryId)}` : "";
    return this.request("GET", `/api/v1/read/home${qs}`);
  }
  getPending(): Promise<PendingObjectDto[]> {
    return this.request("GET", "/api/v1/pending");
  }
  getLibraries(browse?: LibraryBrowseScope): Promise<LibraryDto[]> {
    return this.getCatalog(browse ? `/api/v1/libraries?browse=${browse}` : "/api/v1/libraries");
  }
  getItemDetail(itemId: string): Promise<MediaItemDetailDto> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}`);
  }
  /** Movies, a page at a time, sorted and filtered on the server. */
  browseMovies(p: MovieBrowseParams = {}): Promise<MovieBrowseResponse> {
    const q = new URLSearchParams();
    if (p.sort) q.set("sort", p.sort);
    if (p.order) q.set("order", p.order);
    if (p.unwatched) q.set("unwatched", "true");
    if (p.genre) q.set("genre", p.genre);
    if (p.decade != null) q.set("decade", String(p.decade));
    if (p.libraryId) q.set("library_id", p.libraryId);
    if (p.offset) q.set("offset", String(p.offset));
    if (p.limit) q.set("limit", String(p.limit));
    const qs = q.toString();
    return this.getCatalog(`/api/v1/watch/movies${qs ? `?${qs}` : ""}`);
  }
  /** The collections a title is part of, with their titles. */
  getItemCollections(itemId: string): Promise<CollectionDetailResponse[]> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/collections`);
  }
  getItemChildren(itemId: string): Promise<MediaItemSummaryDto[]> {
    return this.request(
      "GET",
      `/api/v1/items/${encodeURIComponent(itemId)}/children`
    );
  }
  /** The aired episodes a show or season doesn't have, from the provider's episode lists. */
  getMissingEpisodes(itemId: string): Promise<MissingEpisodeDto[]> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/missing-episodes`);
  }
  search(q: string, tab?: string, signal?: AbortSignal): Promise<MediaItemSummaryDto[]> {
    const params = new URLSearchParams({ q });
    if (tab) params.set("tab", tab);
    return this.request("GET", `/api/v1/search?${params.toString()}`, undefined, true, { signal });
  }
  updateProgress(itemId: string, req: UpdateProgressRequest): Promise<ProgressDto> {
    return this.request(
      "PUT",
      `/api/v1/progress/${encodeURIComponent(itemId)}`,
      req
    );
  }

  // Identification
  identifyProbe(req: IdentifyProbeRequest, signal?: AbortSignal): Promise<IdentifyProbeResponse> {
    return this.request("POST", "/api/v1/identify/probe", req, true, { signal, onDirectFailure: "relay" });
  }
  /** `artist` narrows music by artist and books by author. */
  identifySearch(kind: string, query: string, artist?: string): Promise<IdentifyCandidateDto[]> {
    const by = artist?.trim() ? `&artist=${encodeURIComponent(artist.trim())}` : "";
    return this.request(
      "GET",
      `/api/v1/identify/search?kind=${encodeURIComponent(kind)}&q=${encodeURIComponent(query)}${by}`
    );
  }
  identifyItem(itemId: string, req: IdentifyItemRequest): Promise<{ item_id: string }> {
    return this.request(
      "POST",
      `/api/v1/items/${encodeURIComponent(itemId)}/identify`,
      req
    );
  }

  // Review tools: the metadata editor and Pending bulk actions
  /** Saves edits (absent fields stay, `null` clears) and locks the item unless `locked` is false. */
  updateItemMetadata(itemId: string, req: UpdateItemMetadataRequest): Promise<MediaItemDetailDto> {
    return this.request("PATCH", `/api/v1/items/${encodeURIComponent(itemId)}/metadata`, req);
  }
  /** Covers and backdrops the item's catalogs offer. */
  itemArtwork(itemId: string): Promise<ArtworkCandidateDto[]> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/artwork`);
  }
  /** Stores one of the offered pictures; set it with `updateItemMetadata`. */
  fetchItemArtwork(itemId: string, url: string): Promise<{ artifact_id: string }> {
    return this.request("POST", `/api/v1/items/${encodeURIComponent(itemId)}/artwork`, { url });
  }
  applyPendingSuggestions(picks: SuggestionPickDto[]): Promise<BulkResultDto> {
    return this.request("POST", "/api/v1/pending/apply-suggestions", { picks });
  }
  identifyPendingGroup(req: IdentifyGroupRequest): Promise<BulkResultDto> {
    return this.request("POST", "/api/v1/pending/identify-group", req);
  }

  // Playback & Transcoding
  createPlaybackSession(
    req: CreatePlaybackSessionRequest
  ): Promise<PlaybackSessionResponse> {
    return this.request("POST", "/api/v1/playback/session", req, true, { onDirectFailure: "relay" });
  }
  /** A fresh signed link for an S3-direct session, before (or after) the old one expires. */
  renewPlaybackSession(sessionId: string): Promise<RenewedPlaybackDto> {
    return this.request("POST", `/api/v1/playback/session/${encodeURIComponent(sessionId)}/renew`, undefined, true, {
      onDirectFailure: "relay",
    });
  }
  listActivePlayers(signal?: AbortSignal): Promise<ActivePlayerDto[]> {
    return this.request("GET", "/api/v1/playback/players", undefined, true, { signal });
  }
  reportPlayer(sessionId: string, update: ReportPlayerRequest, opts: Pick<RequestInit, "keepalive" | "signal"> = {}): Promise<PlayerCommand | undefined> {
    return this.request("PUT", `/api/v1/playback/session/${encodeURIComponent(sessionId)}/player`, update, true, opts);
  }
  controlPlayer(playerId: string, request: ControlPlayerRequest, signal?: AbortSignal): Promise<PlayerControls> {
    return this.request("POST", `/api/v1/playback/players/${encodeURIComponent(playerId)}/command`, request, true, { signal });
  }
  prepareQueueMove(playerId: string, signal?: AbortSignal): Promise<QueueMoveDto> {
    return this.request("GET", `/api/v1/playback/players/${encodeURIComponent(playerId)}/move`, undefined, true, { signal });
  }
  finishQueueMove(playerId: string, request: FinishMoveRequest, signal?: AbortSignal): Promise<PlayerControls> {
    return this.request("POST", `/api/v1/playback/players/${encodeURIComponent(playerId)}/move`, request, true, { signal });
  }

  // Resume on launch
  /** This device's last app state for the session's profile; else the newest from elsewhere. */
  getLaunchState(deviceId: string, platform: string): Promise<LaunchStateDto | null> {
    const q = new URLSearchParams({ device_id: deviceId, platform });
    return this.request("GET", `/api/v1/me/launch-state?${q}`);
  }
  /** `keepalive` lets the save finish while the page unloads. */
  putLaunchState(req: PutLaunchStateRequest, opts: { keepalive?: boolean } = {}): Promise<void> {
    return this.request("PUT", "/api/v1/me/launch-state", req, true, { keepalive: opts.keepalive ?? false });
  }
  stopTranscode(sessionId: string): Promise<void> {
    return this.request(
      "DELETE",
      `/api/v1/transcode/${encodeURIComponent(sessionId)}`
    );
  }

  // Resumable Uploads
  listUploadTargets(): Promise<UploadTargetDto[]> {
    return this.request("GET", "/api/v1/uploads/targets");
  }
  createUpload(req: CreateUploadRequest, signal?: AbortSignal): Promise<UploadSessionResponse> {
    return this.request("POST", "/api/v1/uploads", req, true, { signal });
  }
  cancelUpload(uploadId: string, signal?: AbortSignal): Promise<void> {
    return this.request("DELETE", `/api/v1/uploads/${encodeURIComponent(uploadId)}`, undefined, true, { signal });
  }
  presignUploadPart(
    uploadId: string,
    partNumber: number,
    signal?: AbortSignal
  ): Promise<PresignUploadPartResponse> {
    return this.request(
      "GET",
      `/api/v1/uploads/${encodeURIComponent(uploadId)}/parts/${partNumber}/presign`,
      undefined, true, { signal }
    );
  }
  private async uploadTransfer(
    path: string,
    chunk: { offset: number; body: Blob } | null,
    signal?: AbortSignal,
  ): Promise<Response> {
    const headers: Record<string, string> = {};
    if (chunk) {
      headers["Upload-Offset"] = String(chunk.offset);
      headers["Content-Type"] = "application/octet-stream";
    }
    const response = await this.fetchAuthorized(path, {
      method: chunk ? "PATCH" : "HEAD", headers, body: chunk?.body, cache: "no-store", signal,
    }, true, chunk ? "throw" : "relay");
    signal?.throwIfAborted();
    if (!response.ok) {
      const operation = chunk ? "Chunk upload" : "Checking upload progress";
      throw new PrismApiError(response.status, "upload_chunk_failed", `${operation} failed (${response.status})`);
    }
    return response;
  }

  async patchUploadChunk(
    uploadId: string,
    offset: number,
    chunk: Uint8Array | Blob,
    { resume = false, signal }: { resume?: boolean; signal?: AbortSignal } = {}
  ): Promise<{ offset: number; etag: string }> {
    const scope = this.profileSignal;
    const path = `/api/v1/uploads/${encodeURIComponent(uploadId)}`;
    const body = chunk instanceof Blob ? chunk : new Blob([chunk.slice()]);
    const end = offset + body.size;
    const confirmed = async () => {
      scope.throwIfAborted();
      return uploadOffset(await this.uploadTransfer(path, null, signal), offset, end);
    };
    if (resume && await confirmed() === end) return { offset: end, etag: "" };
    for (let attempt = 0; ; attempt++) {
      scope.throwIfAborted();
      let response: Response;
      try {
        response = await this.uploadTransfer(path, { offset, body }, signal);
      } catch (error) {
        signal?.throwIfAborted();
        const delayedCommit = (resume || attempt === 1) && error instanceof PrismApiError && error.status === 409;
        if (!delayedCommit && !ambiguousUploadFailure(error)) throw error;
        if (await confirmed() === end) return { offset: end, etag: "" };
        if (attempt === 1) throw error;
        continue;
      }
      return {
        offset: uploadOffset(response, end),
        etag: (response.headers.get("ETag") ?? "").replaceAll('"', ""),
      };
    }
  }
  async completeUpload(
    uploadId: string,
    req: CompleteUploadRequest,
    signal?: AbortSignal
  ): Promise<{ upload_id: string; source_object_id: string; item_ids: string[] }> {
    const path = `/api/v1/uploads/${encodeURIComponent(uploadId)}/complete`;
    const scope = this.profileSignal;
    try {
      return await this.request("POST", path, req, true, { signal, onDirectFailure: "relay" });
    } catch (error) {
      if (!(error instanceof SyntaxError || ambiguousUploadFailure(error))) throw error;
      scope.throwIfAborted();
      return this.request("POST", path, req, true, { signal, onDirectFailure: "relay" });
    }
  }

  // Admin APIs
  listStorageConnections(): Promise<StorageConnectionDto[]> {
    return this.request("GET", "/api/v1/admin/storage-connections");
  }
  createStorageConnection(
    req: CreateStorageConnectionRequest
  ): Promise<StorageConnectionDto> {
    return this.request("POST", "/api/v1/admin/storage-connections", req);
  }
  testStorageConnection(connId: string): Promise<StorageConnectionTestResponse> {
    return this.request(
      "POST",
      `/api/v1/admin/storage-connections/${encodeURIComponent(connId)}/test`
    );
  }
  listSources(): Promise<SourceDto[]> {
    return this.request("GET", "/api/v1/admin/sources");
  }
  createSource(req: CreateSourceRequest): Promise<SourceDto> {
    return this.request("POST", "/api/v1/admin/sources", req);
  }
  updateSource(sourceId: string, req: UpdateSourceRequest): Promise<SourceDto> {
    return this.request("PATCH", `/api/v1/admin/sources/${encodeURIComponent(sourceId)}`, req);
  }
  /**
   * Removes a source from Prism with what was filed from it; its files are never touched. An
   * encrypted source needs `forgetEncryptionKeys`: Prism holds the only keys to its files.
   */
  deleteSource(sourceId: string, forgetEncryptionKeys = false): Promise<RemovedResponse> {
    const query = forgetEncryptionKeys ? "?forget_encryption_keys=true" : "";
    return this.request("DELETE", `/api/v1/admin/sources/${encodeURIComponent(sourceId)}${query}`);
  }
  scanSource(sourceId: string): Promise<{ source_id: string; total_objects: number }> {
    return this.request(
      "POST",
      `/api/v1/admin/sources/${encodeURIComponent(sourceId)}/scan`
    );
  }
  createLibrary(req: CreateLibraryRequest): Promise<LibraryDto> {
    return this.request("POST", "/api/v1/admin/libraries", req);
  }
  scanLibrary(libraryId: string): Promise<{ library_id: string; total_objects: number }> {
    return this.request(
      "POST",
      `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}/scan`
    );
  }
  /** Renames a library or sets its type, picture or color (`null` clears one). */
  updateLibrary(libraryId: string, req: UpdateLibraryRequest): Promise<LibraryDto> {
    return this.request("PATCH", `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}`, req);
  }
  /** Replaces the sources a library files from (in priority order). */
  setLibrarySources(libraryId: string, sources: LibrarySourceAttachmentDto[]): Promise<void> {
    return this.request("PUT", `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}/sources`, { sources });
  }
  /** Every library's files, size, items by kind and pending count. */
  libraryStats(): Promise<LibraryStatsDto[]> {
    return this.request("GET", "/api/v1/admin/library-stats");
  }
  /** Sets another user's name, profile picture or color (`null` clears one). */
  updateUserAppearance(userId: string, req: UpdateAppearanceRequest): Promise<UserDto> {
    return this.request("PATCH", `/api/v1/admin/users/${encodeURIComponent(userId)}/appearance`, req);
  }
  /** The signed-in account's own name, profile picture or color. */
  updateMe(req: UpdateAppearanceRequest): Promise<UserDto> {
    return this.request("PATCH", "/api/v1/me", req);
  }
  /** Stores a picture (PNG, JPEG, WebP or GIF, up to 12 MB) for a library image or profile picture. */
  async uploadImage(file: Blob): Promise<{ artifact_id: string }> {
    const headers: Record<string, string> = { "Content-Type": file.type || "application/octet-stream" };
    const token = this.config.getAccessToken?.();
    if (token) headers["Authorization"] = `Bearer ${token}`;
    const res = await fetch(`${this.activeBaseUrl}/api/v1/images`, { method: "POST", headers, body: file });
    if (!res.ok) {
      let message = `Upload failed (${res.status})`;
      try {
        const err = (await res.json()) as { message?: string };
        if (err.message) message = err.message;
      } catch {
        // not JSON
      }
      throw new PrismApiError(res.status, "image_upload_failed", message);
    }
    return (await res.json()) as { artifact_id: string };
  }
  /** Removes a library and everything filed in it; its sources and their files stay. */
  deleteLibrary(libraryId: string): Promise<RemovedResponse> {
    return this.request("DELETE", `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}`);
  }
  /**
   * Rescans the library from scratch (a job): scans its sources, then identifies again every
   * item that was identified automatically, failed or never matched. Hand-identified items stay.
   */
  reidentifyLibrary(libraryId: string): Promise<ReidentifyLibraryResponse> {
    return this.request("POST", `/api/v1/admin/libraries/${encodeURIComponent(libraryId)}/reidentify`);
  }
  listUsers(): Promise<UserDto[]> {
    return this.request("GET", "/api/v1/admin/users");
  }
  createUser(req: CreateUserRequest): Promise<UserDto> {
    return this.request("POST", "/api/v1/admin/users", req);
  }
  getUser(userId: string): Promise<UserDto> {
    return this.request("GET", `/api/v1/admin/users/${encodeURIComponent(userId)}`);
  }
  /**
   * Role, status, password and limits. The owner can't be demoted or disabled, nor can you.
   * Disabling or a new password signs the user out everywhere. `null` clears a limit.
   */
  updateUser(userId: string, req: Partial<UpdateUserRequest>): Promise<UserDto> {
    return this.request("PATCH", `/api/v1/admin/users/${encodeURIComponent(userId)}`, req);
  }
  deleteUser(userId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/admin/users/${encodeURIComponent(userId)}`);
  }
  getUserPermissions(userId: string): Promise<UserLibraryPermissionDto[]> {
    return this.request("GET", `/api/v1/admin/users/${encodeURIComponent(userId)}/permissions`);
  }
  listUserSessions(userId: string): Promise<SessionDto[]> {
    return this.request("GET", `/api/v1/admin/users/${encodeURIComponent(userId)}/sessions`);
  }
  revokeUserSession(userId: string, sessionId: string): Promise<void> {
    return this.request(
      "DELETE",
      `/api/v1/admin/users/${encodeURIComponent(userId)}/sessions/${encodeURIComponent(sessionId)}`,
    );
  }
  /** Signs the user out everywhere (your own device stays signed in). */
  revokeAllUserSessions(userId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/admin/users/${encodeURIComponent(userId)}/sessions`);
  }
  listUserProfiles(userId: string): Promise<ProfileDto[]> {
    return this.request("GET", `/api/v1/admin/users/${encodeURIComponent(userId)}/profiles`);
  }
  createUserProfile(userId: string, req: UpsertProfileRequest): Promise<ProfileDto> {
    return this.request("POST", `/api/v1/admin/users/${encodeURIComponent(userId)}/profiles`, req);
  }
  updateUserProfile(userId: string, profileId: string, req: UpsertProfileRequest): Promise<ProfileDto> {
    return this.request(
      "PUT",
      `/api/v1/admin/users/${encodeURIComponent(userId)}/profiles/${encodeURIComponent(profileId)}`,
      req,
    );
  }
  deleteUserProfile(userId: string, profileId: string): Promise<void> {
    return this.request(
      "DELETE",
      `/api/v1/admin/users/${encodeURIComponent(userId)}/profiles/${encodeURIComponent(profileId)}`,
    );
  }
  getUserActivity(userId: string): Promise<UserActivityResponse> {
    return this.request("GET", `/api/v1/admin/users/${encodeURIComponent(userId)}/activity`);
  }
  /** Admin dashboard: traffic, usage, top titles and recent plays over a range. */
  dashboardSummary(range: DashboardRange): Promise<DashboardSummaryDto> {
    return this.request("GET", `/api/v1/admin/dashboard?range=${range}`);
  }
  /** Streams playing now, from heartbeats and live transcodes. */
  nowPlaying(): Promise<NowPlayingDto[]> {
    return this.request("GET", "/api/v1/admin/dashboard/now-playing");
  }
  /** Ends a live transcode. */
  stopStream(transcodeSessionId: string): Promise<void> {
    return this.request("POST", `/api/v1/admin/dashboard/streams/${encodeURIComponent(transcodeSessionId)}/stop`);
  }
  listMySessions(): Promise<SessionDto[]> {
    return this.request("GET", "/api/v1/me/sessions");
  }
  revokeMySession(sessionId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/me/sessions/${encodeURIComponent(sessionId)}`);
  }
  /** Needs the current password; signs out your other devices. */
  changePassword(req: ChangePasswordRequest): Promise<void> {
    return this.request("POST", "/api/v1/me/password", req);
  }
  getMyActivity(): Promise<UserActivityResponse> {
    return this.request("GET", "/api/v1/me/activity");
  }
  setUserPermissions(
    userId: string,
    req: SetUserPermissionsRequest
  ): Promise<void> {
    return this.request(
      "PUT",
      `/api/v1/admin/users/${encodeURIComponent(userId)}/permissions`,
      req
    );
  }
  getTranscodeSettings(): Promise<TranscodeSettingsDto> {
    return this.request("GET", "/api/v1/admin/settings/transcode");
  }
  updateTranscodeSettings(settings: TranscodeSettingsUpdate): Promise<TranscodeSettingsDto> {
    return this.request("PUT", "/api/v1/admin/settings/transcode", settings);
  }
  resetTranscodeSettings(): Promise<TranscodeSettingsDto> {
    return this.request("DELETE", "/api/v1/admin/settings/transcode");
  }

  getProviderSettings(): Promise<ProviderSettingsDto> {
    return this.request("GET", "/api/v1/admin/settings/providers");
  }
  updateProviderSettings(req: ProviderSettingsDto): Promise<ProviderSettingsDto> {
    return this.request("PUT", "/api/v1/admin/settings/providers", req);
  }
  listOfflineDevices(): Promise<OfflineDeviceListResponse> {
    return this.request("GET", "/api/v1/offline/devices");
  }
  /** Registers a device (with the active profile) or renames it and changes its budget. */
  upsertOfflineDevice(deviceId: string, req: UpsertOfflineDeviceRequest): Promise<OfflineDeviceDto> {
    return this.request("PUT", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}`, req);
  }
  deleteOfflineDevice(deviceId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}`);
  }
  createOfflineRule(deviceId: string, req: UpsertOfflineRuleRequest): Promise<OfflineDeviceDto> {
    return this.request("POST", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}/rules`, req);
  }
  updateOfflineRule(deviceId: string, ruleId: string, req: UpsertOfflineRuleRequest): Promise<OfflineDeviceDto> {
    return this.request("PUT", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}/rules/${ruleId}`, req);
  }
  deleteOfflineRule(deviceId: string, ruleId: string): Promise<OfflineDeviceDto> {
    return this.request("DELETE", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}/rules/${ruleId}`);
  }
  /** What the device should hold now, in order and cut to its budget. */
  /** The Listen tree for car head units; `node` comes from a parent's child `id`. */
  carBrowse(node?: string, deviceId?: string): Promise<CarBrowseResponse> {
    const q = new URLSearchParams();
    if (node) q.set("node", node);
    if (deviceId) q.set("device_id", deviceId);
    const qs = q.toString();
    return this.request("GET", `/api/v1/car/browse${qs ? `?${qs}` : ""}`);
  }
  getOfflinePlan(deviceId: string, options?: { preview: boolean }): Promise<OfflinePlanResponse> {
    const preview = options?.preview ? "&preview=true" : "";
    return this.request("GET", `/api/v1/offline/plan?device_id=${encodeURIComponent(deviceId)}${preview}`);
  }
  openOfflineDownload(deviceId: string, req: OfflineDownloadRequest): Promise<OfflineDownloadDto> {
    return this.request("POST", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}/download`, req);
  }
  reportOfflineFiles(deviceId: string, files: OfflineHeldFileDto[]): Promise<OfflineDeviceDto> {
    return this.request("POST", `/api/v1/offline/devices/${encodeURIComponent(deviceId)}/report`, { files });
  }
  /** Mints a short-lived, single-file signed worker URL for Chromecast or AirPlay. */
  createCastLink(req: CreateCastLinkRequest): Promise<CastLinkResponse> {
    return this.request("POST", "/api/v1/cast/links", req);
  }
  revokeCastLink(linkId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/cast/links/${linkId}`);
  }
  getCastConfig(): Promise<CastConfigResponse> {
    return this.request("GET", "/api/v1/cast/config");
  }
  updateCastSettings(req: UpdateCastSettingsRequest): Promise<CastConfigResponse> {
    return this.request("PUT", "/api/v1/admin/settings/cast", req);
  }
  startDeviceCode(req: DeviceCodeStartRequest): Promise<DeviceCodeStartResponse> {
    return this.request("POST", "/api/v1/auth/device/start", req, false, { signal: this.sessionSignal });
  }
  pollDeviceCode(req: DeviceCodePollRequest): Promise<DeviceCodePollResponse> {
    return this.request("POST", "/api/v1/auth/device/token", req, false, { signal: this.sessionSignal });
  }
  lookupDeviceCode(code: string): Promise<DeviceCodeLookupResponse> {
    return this.request("GET", `/api/v1/auth/device/lookup?code=${encodeURIComponent(code)}`);
  }
  approveDeviceCode(req: DeviceCodeApproveRequest): Promise<void> {
    return this.request("POST", "/api/v1/auth/device/approve", req);
  }
  /** A comic's pages, reading direction, how to fetch pages and the saved page. */
  getComicManifest(itemId: string): Promise<ComicManifestResponse> {
    return this.request("GET", `/api/v1/items/${itemId}/comic`);
  }
  /** One page the worker extracted from an archive the client can't read by range. */
  getComicPage(manifest: Pick<ComicManifestResponse, "page_url_template">, index: number, signal: AbortSignal): Promise<Blob> {
    return this.requestBlob(manifest.page_url_template.replace("{index}", String(index)), signal);
  }
  getMetricsSettings(): Promise<MetricsSettingsDto> {
    return this.request("GET", "/api/v1/admin/settings/metrics");
  }
  /** Turning metrics on returns the scrape token once; the server keeps only its hash. */
  updateMetricsSettings(enabled: boolean): Promise<MetricsTokenResponse> {
    return this.request("PUT", "/api/v1/admin/settings/metrics", { enabled });
  }
  rotateMetricsToken(): Promise<MetricsTokenResponse> {
    return this.request("POST", "/api/v1/admin/settings/metrics/token");
  }
  getRelaySettings(): Promise<RelaySettingsDto> {
    return this.request("GET", "/api/v1/admin/settings/relay");
  }
  updateRelaySettings(req: RelaySettingsDto): Promise<RelaySettingsDto> {
    return this.request("PUT", "/api/v1/admin/settings/relay", req);
  }
  listJobs(): Promise<JobDto[]> {
    return this.request("GET", "/api/v1/admin/jobs");
  }
  /** The import activity feed: what each job works on and whether it runs, waits or is in line. */
  activity(libraryId?: string): Promise<ActivityDto> {
    return this.request("GET", `/api/v1/admin/activity${libraryId ? `?library_id=${encodeURIComponent(libraryId)}` : ""}`);
  }
  /** Runs a failed job again. */
  retryJob(jobId: string): Promise<void> {
    return this.request("POST", `/api/v1/admin/jobs/${jobId}/retry`);
  }

  // Playlists, ratings, history & stats
  listPlaylists(): Promise<PlaylistDto[]> {
    return this.request("GET", "/api/v1/playlists");
  }
  createPlaylist(req: CreatePlaylistRequest): Promise<PlaylistDetailResponse> {
    return this.request("POST", "/api/v1/playlists", req);
  }
  getPlaylist(id: string): Promise<PlaylistDetailResponse> {
    return this.request("GET", `/api/v1/playlists/${encodeURIComponent(id)}`);
  }
  /** Records that the caller started playing this playlist (for the recently used shelf). */
  markPlaylistPlayed(id: string): Promise<void> {
    return this.request("POST", `/api/v1/playlists/${encodeURIComponent(id)}/played`);
  }
  updatePlaylist(id: string, req: UpdatePlaylistRequest): Promise<PlaylistDetailResponse> {
    return this.request("PATCH", `/api/v1/playlists/${encodeURIComponent(id)}`, req);
  }
  deletePlaylist(id: string): Promise<void> {
    return this.request("DELETE", `/api/v1/playlists/${encodeURIComponent(id)}`);
  }
  previewSmartPlaylist(req: SmartPlaylistPreviewRequest): Promise<MediaItemSummaryDto[]> {
    return this.request("POST", "/api/v1/playlists/smart/preview", req, true, { onDirectFailure: "relay" });
  }
  addPlaylistItems(id: string, itemIds: string[]): Promise<PlaylistDetailResponse> {
    return this.request("POST", `/api/v1/playlists/${encodeURIComponent(id)}/items`, { item_ids: itemIds });
  }
  removePlaylistEntry(id: string, entryId: string): Promise<PlaylistDetailResponse> {
    return this.request(
      "DELETE",
      `/api/v1/playlists/${encodeURIComponent(id)}/items/${encodeURIComponent(entryId)}`
    );
  }
  reorderPlaylist(id: string, entryIds: string[]): Promise<PlaylistDetailResponse> {
    return this.request("PUT", `/api/v1/playlists/${encodeURIComponent(id)}/order`, { entry_ids: entryIds });
  }
  setPlaylistCollaborator(id: string, username: string, canEdit: boolean): Promise<PlaylistDetailResponse> {
    return this.request("PUT", `/api/v1/playlists/${encodeURIComponent(id)}/collaborators`, {
      username,
      can_edit: canEdit,
    });
  }
  removePlaylistCollaborator(id: string, userId: string): Promise<void> {
    return this.request(
      "DELETE",
      `/api/v1/playlists/${encodeURIComponent(id)}/collaborators/${encodeURIComponent(userId)}`
    );
  }
  getItemRating(itemId: string): Promise<ItemRatingDto> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/rating`);
  }
  setItemRating(itemId: string, rating: number | null, favorite: boolean | null): Promise<ItemRatingDto> {
    return this.request("PUT", `/api/v1/items/${encodeURIComponent(itemId)}/rating`, { rating, favorite });
  }
  getItemLoudness(itemId: string): Promise<LoudnessDto | null> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/loudness`);
  }
  listHistory(kind?: string, limit = 50): Promise<PlayHistoryEntryDto[]> {
    const q = new URLSearchParams({ limit: String(limit) });
    if (kind) q.set("kind", kind);
    return this.request("GET", `/api/v1/me/history?${q.toString()}`);
  }
  getListeningStats(range: "week" | "month" | "year" | "all"): Promise<ListeningStatsResponse> {
    return this.request("GET", `/api/v1/me/stats/listening?range=${range}`);
  }
  getPlaybackPreferences(): Promise<PlaybackPreferencesDto> {
    return this.request("GET", "/api/v1/me/preferences/playback");
  }
  setPlaybackPreferences(req: PlaybackPreferencesDto): Promise<PlaybackPreferencesDto> {
    return this.request("PUT", "/api/v1/me/preferences/playback", req);
  }
  getItemPrefs(itemId: string): Promise<UserItemPrefsDto> {
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/prefs`);
  }
  setItemPrefs(itemId: string, req: UpdateUserItemPrefsRequest): Promise<UserItemPrefsDto> {
    return this.request("PUT", `/api/v1/items/${encodeURIComponent(itemId)}/prefs`, req);
  }
  analyzeMissingLoudness(): Promise<{ enqueued: number }> {
    return this.request("POST", "/api/v1/admin/loudness/analyze");
  }

  // Opt-in identification helpers (AcoustID / keyframe hashing) and analysis feature flags
  getFeatureSettings(): Promise<FeatureSettingsDto> {
    return this.request("GET", "/api/v1/admin/settings/features");
  }
  updateFeatureSettings(req: Partial<UpdateFeatureSettingsRequest>): Promise<FeatureSettingsDto> {
    return this.request("PUT", "/api/v1/admin/settings/features", req);
  }
  analyzeFingerprints(sourceObjectId?: string | null): Promise<AnalyzeFingerprintsResponse> {
    return this.request("POST", "/api/v1/admin/fingerprints/analyze", { source_object_id: sourceObjectId ?? null });
  }
  getIdentifySuggestions(sourceObjectId: string): Promise<IdentifySuggestionsResponse> {
    return this.request("GET", `/api/v1/pending/${encodeURIComponent(sourceObjectId)}/suggestions`);
  }
  applyIdentifySuggestion(sourceObjectId: string, suggestionId: string): Promise<{ item_ids: string[]; identified: boolean }> {
    return this.request(
      "POST",
      `/api/v1/pending/${encodeURIComponent(sourceObjectId)}/suggestions/${encodeURIComponent(suggestionId)}/apply`
    );
  }

  // Profiles (parental / kids)
  listProfiles(): Promise<ProfileListResponse> {
    return this.request("GET", "/api/v1/me/profiles");
  }
  createProfile(req: UpsertProfileRequest): Promise<ProfileDto> {
    return this.request("POST", "/api/v1/me/profiles", req);
  }
  updateProfile(profileId: string, req: UpsertProfileRequest): Promise<ProfileDto> {
    return this.request("PUT", `/api/v1/me/profiles/${profileId}`, req);
  }
  deleteProfile(profileId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/me/profiles/${profileId}`);
  }
  async selectProfile(req: SelectProfileRequest): Promise<ProfileListResponse> {
    const scope = this.profileSignal;
    const profiles = await this.request<ProfileListResponse>("POST", "/api/v1/me/profiles/select", req);
    scope.throwIfAborted();
    this.invalidateProfile();
    return profiles;
  }
  getRestrictions(): Promise<EffectiveRestrictionsDto> {
    return this.request("GET", "/api/v1/me/restrictions");
  }

  // Collections / box sets
  listCollections(): Promise<CollectionDto[]> {
    return this.getCatalog("/api/v1/collections");
  }
  createCollection(req: UpsertCollectionRequest): Promise<CollectionDetailResponse> {
    return this.request("POST", "/api/v1/collections", req);
  }
  getCollection(collectionId: string): Promise<CollectionDetailResponse> {
    return this.request("GET", `/api/v1/collections/${collectionId}`);
  }
  updateCollection(collectionId: string, req: UpsertCollectionRequest): Promise<CollectionDetailResponse> {
    return this.request("PUT", `/api/v1/collections/${collectionId}`, req);
  }
  /** Name, description, picture and color; `null` clears one. */
  patchCollection(collectionId: string, req: UpdateCollectionRequest): Promise<CollectionDetailResponse> {
    return this.request("PATCH", `/api/v1/collections/${collectionId}`, req);
  }
  /** These items first, in this order. */
  reorderCollection(collectionId: string, itemIds: string[]): Promise<CollectionDetailResponse> {
    return this.request("PUT", `/api/v1/collections/${collectionId}/order`, { item_ids: itemIds });
  }
  deleteCollection(collectionId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/collections/${collectionId}`);
  }
  addCollectionItem(collectionId: string, itemId: string, position?: number | null): Promise<CollectionDetailResponse> {
    return this.request("POST", `/api/v1/collections/${collectionId}/items`, { item_id: itemId, position: position ?? null });
  }
  removeCollectionItem(collectionId: string, itemId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/collections/${collectionId}/items/${itemId}`);
  }

  // Intro / credits / recap markers
  listItemMarkers(itemId: string): Promise<MediaMarkerDto[]> {
    return this.request("GET", `/api/v1/items/${itemId}/markers`);
  }
  setItemMarker(itemId: string, req: SetMarkerRequest): Promise<MediaMarkerDto[]> {
    return this.request("PUT", `/api/v1/items/${itemId}/markers/${req.marker_type}`, req);
  }
  deleteItemMarker(itemId: string, markerType: MarkerType): Promise<void> {
    return this.request("DELETE", `/api/v1/items/${itemId}/markers/${markerType}`);
  }
  detectItemMarkers(itemId: string): Promise<{ queued: boolean }> {
    return this.request("POST", `/api/v1/items/${itemId}/markers/detect`);
  }

  // Highlights, bookmarks & notes
  listAnnotations(itemId: string, since?: string | null): Promise<AnnotationListResponse> {
    const q = since ? `?since=${encodeURIComponent(since)}` : "";
    return this.request("GET", `/api/v1/items/${encodeURIComponent(itemId)}/annotations${q}`);
  }
  createAnnotation(itemId: string, req: CreateAnnotationRequest): Promise<AnnotationDto> {
    return this.request("POST", `/api/v1/items/${encodeURIComponent(itemId)}/annotations`, req);
  }
  updateAnnotation(annotationId: string, req: UpdateAnnotationRequest): Promise<AnnotationDto> {
    return this.request("PATCH", `/api/v1/annotations/${encodeURIComponent(annotationId)}`, req);
  }
  deleteAnnotation(annotationId: string, expectedUpdatedAt?: string): Promise<void> {
    const query = expectedUpdatedAt ? `?expected_updated_at=${encodeURIComponent(expectedUpdatedAt)}` : "";
    return this.request("DELETE", `/api/v1/annotations/${encodeURIComponent(annotationId)}${query}`);
  }
  exportItemAnnotations(itemId: string): Promise<string> {
    return this.requestText(`/api/v1/items/${encodeURIComponent(itemId)}/annotations/export`);
  }
  exportAllAnnotations(): Promise<string> {
    return this.requestText("/api/v1/me/annotations/export");
  }

  // Bookshelves, goals & series
  listBookshelves(): Promise<BookshelfDto[]> {
    return this.request("GET", "/api/v1/bookshelves");
  }
  createBookshelf(name: string, description: string | null = null): Promise<BookshelfDto> {
    return this.request("POST", "/api/v1/bookshelves", { name, description });
  }
  getBookshelf(shelfId: string): Promise<BookshelfDetailResponse> {
    return this.request("GET", `/api/v1/bookshelves/${encodeURIComponent(shelfId)}`);
  }
  updateBookshelf(shelfId: string, name: string, description: string | null = null): Promise<BookshelfDto> {
    return this.request("PATCH", `/api/v1/bookshelves/${encodeURIComponent(shelfId)}`, { name, description });
  }
  deleteBookshelf(shelfId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/bookshelves/${encodeURIComponent(shelfId)}`);
  }
  addToBookshelf(shelfId: string, itemId: string): Promise<BookshelfDto> {
    return this.request("POST", `/api/v1/bookshelves/${encodeURIComponent(shelfId)}/items`, { item_id: itemId });
  }
  removeFromBookshelf(shelfId: string, itemId: string): Promise<void> {
    return this.request(
      "DELETE",
      `/api/v1/bookshelves/${encodeURIComponent(shelfId)}/items/${encodeURIComponent(itemId)}`
    );
  }
  listReadingGoals(): Promise<ReadingGoalDto[]> {
    return this.request("GET", "/api/v1/me/reading-goals");
  }
  upsertReadingGoal(req: UpsertReadingGoalRequest): Promise<ReadingGoalDto> {
    return this.request("PUT", "/api/v1/me/reading-goals", req);
  }
  deleteReadingGoal(goalId: string): Promise<void> {
    return this.request("DELETE", `/api/v1/me/reading-goals/${encodeURIComponent(goalId)}`);
  }
  getSeriesProgress(): Promise<SeriesProgressDto[]> {
    return this.request("GET", "/api/v1/me/series-progress");
  }
  recordReadingSession(req: RecordReadingSessionRequest): Promise<void> {
    return this.request("POST", "/api/v1/me/reading-sessions", req);
  }

  // Watch Together
  createWatchParty(req: CreateWatchPartyRequest): Promise<WatchPartyRoomDto> {
    return this.request("POST", "/api/v1/watch-party", req);
  }
  listWatchParties(): Promise<WatchPartyRoomDto[]> {
    return this.request("GET", "/api/v1/watch-party");
  }
  getWatchParty(roomId: string, signal?: AbortSignal): Promise<WatchPartyRoomDto> {
    return this.request("GET", `/api/v1/watch-party/${encodeURIComponent(roomId)}`, undefined, true, { signal });
  }
  joinWatchParty(inviteCode: string): Promise<WatchPartyRoomDto> {
    return this.request("POST", "/api/v1/watch-party/join", { invite_code: inviteCode });
  }
  leaveWatchParty(roomId: string, signal?: AbortSignal): Promise<void> {
    return this.request("POST", `/api/v1/watch-party/${encodeURIComponent(roomId)}/leave`, undefined, true, { signal });
  }
  closeWatchParty(roomId: string, signal?: AbortSignal): Promise<void> {
    return this.request("DELETE", `/api/v1/watch-party/${encodeURIComponent(roomId)}`, undefined, true, { signal });
  }
  /** Absolute `ws(s)://` URL for a room's sync socket (token in the query string). */
  watchPartySocketUrl(room: Pick<WatchPartyRoomDto, "ws_path">): string | null {
    const token = this.config.getAccessToken?.();
    if (!token) return null;
    const wsBase = this.activeBaseUrl
      ? this.activeBaseUrl.replace(/^http/, "ws")
      : window.location.origin.replace(/^http/, "ws");
    return `${wsBase}${room.ws_path}?token=${encodeURIComponent(token)}`;
  }

  /**
   * Listens to the worker's event socket, which carries only events for this session's user,
   * profile and libraries. The socket reconnects after any drop, backing off from `minDelayMs` to
   * `maxDelayMs` (with jitter). Each attempt uses the current access token, refreshed first when
   * it has expired or the worker closed the socket because the session ended (code 4401).
   * Returns a function that closes it for good.
   */
  connectEvents(onEvent: (event: ServerEvent) => void, options: EventStreamOptions = {}): () => void {
    const scope = this.profileSignal;
    const minDelay = options.minDelayMs ?? 1000;
    const maxDelay = options.maxDelayMs ?? 30_000;
    const Socket = options.webSocket ?? WebSocket;
    let socket: WebSocket | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let stopped = false;
    let failures = 0;
    let everOpened = false;

    const retry = (refresh: boolean) => {
      if (stopped) return;
      const ceiling = Math.min(maxDelay, minDelay * 2 ** failures);
      failures += 1;
      timer = setTimeout(() => void open(refresh), ceiling / 2 + (Math.random() * ceiling) / 2);
    };

    const open = async (refresh: boolean) => {
      timer = null;
      if (stopped) return;
      let token = this.config.getAccessToken?.() ?? null;
      if (refresh || !token || tokenExpired(token)) {
        token = (await this.reauthenticate()) ?? this.config.getAccessToken?.() ?? null;
      }
      if (stopped) return;
      if (!token) {
        retry(false);
        return;
      }
      const ws = new Socket(`${this.eventsSocketBase()}/api/v1/ws?token=${encodeURIComponent(token)}`);
      socket = ws;
      ws.onopen = () => {
        if (stopped || socket !== ws) return;
        failures = 0;
        options.onOpen?.(everOpened);
        everOpened = true;
      };
      ws.onmessage = (msg) => {
        if (stopped || socket !== ws) return;
        let event: ServerEvent;
        try {
          event = JSON.parse(String(msg.data)) as ServerEvent;
        } catch {
          return; // ignore malformed frames
        }
        onEvent(event);
      };
      ws.onclose = (e) => {
        if (socket === ws) socket = null;
        if (stopped) return;
        options.onClose?.();
        retry(e.code === SESSION_ENDED_CLOSE);
      };
    };

    const stop = () => {
      scope.removeEventListener("abort", stop);
      stopped = true;
      if (timer) clearTimeout(timer);
      socket?.close();
      socket = null;
    };
    scope.addEventListener("abort", stop, { once: true });
    void open(false);
    return stop;
  }

  private eventsSocketBase(): string {
    return this.activeBaseUrl
      ? this.activeBaseUrl.replace(/^http/, "ws")
      : window.location.origin.replace(/^http/, "ws");
  }
}

/** The worker closes an event socket with this code when its session ends. */
export const SESSION_ENDED_CLOSE = 4401;

export interface EventStreamOptions {
  /** First reconnect delay (doubled after each failure). Default 1 s. */
  minDelayMs?: number;
  /** Longest reconnect delay. Default 30 s. */
  maxDelayMs?: number;
  /** Called on every open; `reconnected` is true after a drop, when events may have been missed. */
  onOpen?: (reconnected: boolean) => void;
  onClose?: () => void;
  /** WebSocket constructor (tests). */
  webSocket?: typeof WebSocket;
}

/** True when a JWT's `exp` is past (or within 10 s). Unreadable tokens count as fresh. */
export function tokenExpired(token: string, now = Date.now()): boolean {
  const payload = token.split(".")[1];
  if (!payload) return false;
  try {
    const json = JSON.parse(atob(payload.replace(/-/g, "+").replace(/_/g, "/"))) as { exp?: unknown };
    return typeof json.exp === "number" && json.exp * 1000 <= now + 10_000;
  } catch {
    return false;
  }
}

function hexToBytes(hex: string): Uint8Array {
  const clean = hex.trim();
  const out = new Uint8Array(clean.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}
