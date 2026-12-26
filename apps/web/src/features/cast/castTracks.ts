/**
 * Pure helpers between a cast link and the Cast sender SDK: subtitle tracks for the LOAD request
 * and the status messages Prism's receiver sends back.
 */
import type { SubtitleTrackDto } from "@prism/api-client";
import { PRISM_CAST_NAMESPACE, type ReceiverMode, type ReceiverStatusMessage } from "../../castReceiver/resolve";
import type { CastTrack, ChromeCastNamespace } from "./castSdk";

export { PRISM_CAST_NAMESPACE };

export interface CastSubtitleChoice {
  trackId: number;
  label: string;
}

/** WebVTT text tracks for the link's subtitles (track IDs start at 1), and which one to turn on:
 * a forced track first, then the default one. A film can hold forced tracks in many languages, so
 * one from inside the video also needs the default flag. */
export function buildCastTracks(
  subtitles: SubtitleTrackDto[],
  cc: Pick<ChromeCastNamespace, "media">,
): { tracks: CastTrack[]; choices: CastSubtitleChoice[]; activeTrackId: number | null } {
  const tracks = subtitles.map((sub, i) => {
    const track = new cc.media.Track(i + 1, cc.media.TrackType.TEXT);
    track.trackContentId = sub.url;
    track.trackContentType = "text/vtt";
    track.subtype = cc.media.TextTrackType.SUBTITLES;
    track.name = sub.label;
    if (sub.language) track.language = sub.language;
    return track;
  });
  const pick = subtitles.findIndex((s) => s.is_forced && (s.stream_index == null || s.is_default));
  const fallback = subtitles.findIndex((s) => s.is_default);
  const index = pick >= 0 ? pick : fallback;
  return {
    tracks,
    choices: subtitles.map((s, i) => ({ trackId: i + 1, label: s.label })),
    activeTrackId: index >= 0 ? index + 1 : null,
  };
}

export interface ReceiverStatus {
  mode: ReceiverMode | "error";
  note: string | null;
}

/** Parses a message from Prism's receiver; anything else (or malformed JSON) is ignored. */
export function parseReceiverMessage(raw: string): ReceiverStatus | null {
  let msg: Partial<ReceiverStatusMessage>;
  try {
    msg = JSON.parse(raw) as Partial<ReceiverStatusMessage>;
  } catch {
    return null;
  }
  const modes = ["direct-encrypted", "direct", "worker", "error"];
  if (msg?.type !== "status" || typeof msg.mode !== "string" || !modes.includes(msg.mode)) return null;
  return { mode: msg.mode, note: typeof msg.note === "string" ? msg.note : null };
}

/** What the cast controls say about where the receiver is reading the media from. */
export function receiverStatusText(status: ReceiverStatus): string {
  const base = {
    "direct-encrypted": "Decrypting on the TV, straight from storage",
    direct: "Playing straight from storage",
    worker: "Streaming through your Prism server",
    error: "Playback failed on the TV",
  }[status.mode];
  if (status.mode === "error" && status.note) return status.note;
  return status.note ? `${base}. ${status.note}` : base;
}
