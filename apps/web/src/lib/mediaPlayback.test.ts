import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { CreatePlaybackSessionRequest } from "@prism/api-client";
import { createMediaPlayback } from "./mediaPlayback";
import { prismClient } from "./store";

vi.mock("./store", () => ({ prismClient: { createPlaybackSession: vi.fn(), stopTranscode: vi.fn() }, useAuthStore: { getState: () => ({}) } }));
vi.mock("./progressOwner", () => ({ progressOwner: () => "owner" }));
vi.mock("./devicePlaybackPrefs", () => ({ getDevicePlaybackPref: () => false }));

const request: CreatePlaybackSessionRequest = {
  item_id: "song", media_file_id: null, start_position_ms: null, audio_stream_index: null, subtitle_stream_index: null,
  capabilities: { video_codecs: [], audio_codecs: ["mp3"], containers: ["mp3"], supports_s3_direct_decrypt: true, max_bitrate_bps: null },
};
const insecure = { getRandomValues: crypto.getRandomValues.bind(crypto) };

beforeEach(() => {
  vi.stubGlobal("window", {});
  vi.mocked(prismClient.createPlaybackSession).mockResolvedValue({
    session_id: "session", media_file_id: "file", delivery: "worker_stream", decision_reason: "", stream_url: "/api/v1/stream/file",
    expires_at: null, markers: [], series_tracks: null, subtitles: [],
  } as unknown as Awaited<ReturnType<typeof prismClient.createPlaybackSession>>);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

async function decryptsHere(player: "audio" | "video" | "mpv") {
  await createMediaPlayback()(request, {
    signal: new AbortController().signal, owner: "owner", player, onRenewalDenied: vi.fn(),
  });
  return vi.mocked(prismClient.createPlaybackSession).mock.lastCall?.[0].capabilities.supports_s3_direct_decrypt;
}

it.each(["audio", "video"] as const)("lets the worker decrypt %s of any size on a plain http page", async (player) => {
  vi.stubGlobal("crypto", insecure);
  expect(await decryptsHere(player)).toBe(false);
  expect(request.capabilities.supports_s3_direct_decrypt).toBe(true);
});

it.each(["audio", "video", "mpv"] as const)("keeps %s direct on a secure page", async (player) => {
  expect(await decryptsHere(player)).toBe(true);
});

it("keeps direct playback where the app decrypts by itself", async () => {
  vi.stubGlobal("crypto", insecure);
  expect(await decryptsHere("mpv")).toBe(true);
  vi.stubGlobal("window", { __PRISM_PLATFORM__: { resolveEncryptedStreamUrl: vi.fn() } });
  expect(await decryptsHere("video")).toBe(true);
});
