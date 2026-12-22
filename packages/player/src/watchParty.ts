import type { ApiComponents } from "@prism/api-client";
import { mediaDurationMs, mediaPositionMs, seekMediaMs } from "./mediaTimeline";

type Schemas = ApiComponents["schemas"];
export type WatchPartyStateDto = Schemas["WatchPartyStateDto"];
export type WatchPartyMemberDto = Schemas["WatchPartyMemberDto"];
export type WatchPartyRoomDto = Schemas["WatchPartyRoomDto"];
export type WatchPartyChatDto = Schemas["WatchPartyChatDto"];
export type WatchPartyClientMessage = Schemas["WatchPartyClientMessage"];
export type WatchPartyServerMessage = Schemas["WatchPartyServerMessage"];
export type WatchPartyControlMode = Schemas["WatchPartyControlMode"];

/**
 * Minimal media surface the sync controller drives. `HTMLMediaElement` satisfies it through
 * {@link htmlMediaAdapter}; tests use a deterministic fake.
 */
export interface SyncMedia {
  currentTimeMs(): number;
  paused(): boolean;
  play(): Promise<void>;
  pause(): void;
  seek(ms: number): void;
  setRate(rate: number): void;
  /** Enough data is buffered at the current position to start smoothly (and no seek is pending). */
  canPlayThrough(): boolean;
  /** Playback is stalled waiting for data while it should be playing. */
  isStalled(): boolean;
  durationMs(): number | null;
}

export interface SyncClock {
  /** Local wall clock in ms (Date.now()). */
  now(): number;
}

export interface WatchPartySyncOptions {
  send: (msg: WatchPartyClientMessage) => void;
  media: SyncMedia;
  clock?: SyncClock;
  /** Report cadence while playing. */
  reportIntervalMs?: number;
  /** Local seeks are skipped when already within this distance of the target. */
  seekToleranceMs?: number;
  /** A stall must persist this long before the room is asked to re-barrier. */
  stallGraceMs?: number;
  onChange?: (snapshot: WatchPartySnapshot) => void;
}

export interface WatchPartySnapshot {
  state: WatchPartyStateDto | null;
  members: WatchPartyMemberDto[];
  chat: WatchPartyChatDto[];
  you: string | null;
  room: WatchPartyRoomDto | null;
  clockOffsetMs: number | null;
  rttMs: number | null;
  /** The last nudge / hard-seek instruction applied. */
  lastDriftMs: number | null;
  playbackRate: number;
  error: { code: string; message: string } | null;
  closed: string | null;
  /** `play()` was rejected by the browser autoplay policy; a user gesture is needed. */
  autoplayBlocked: boolean;
  isHost: boolean;
  canControl: boolean;
}

const PING_BURST = 6;
const MAX_CLOCK_SAMPLES = 8;
const FROZEN_CLOCK_MS = 200;

/**
 * Client side of Watch Together. The server is authoritative; this controller only:
 * - estimates the server clock offset (NTP-style ping/pong, best-RTT sample wins),
 * - follows barriers (pause → seek → report `ready` once buffered at the barrier position),
 * - starts playback at the shared anchor instant,
 * - reports position so the server can compute drift, and applies its `playbackRate` nudges or
 *   hard seeks,
 * - reports stalls so the whole room waits.
 */
export class WatchPartySyncController {
  private readonly send: (msg: WatchPartyClientMessage) => void;
  private readonly media: SyncMedia;
  private readonly clock: SyncClock;
  private readonly reportIntervalMs: number;
  private readonly seekToleranceMs: number;
  private readonly stallGraceMs: number;
  private readonly onChange?: (snapshot: WatchPartySnapshot) => void;

  private state: WatchPartyStateDto | null = null;
  private members: WatchPartyMemberDto[] = [];
  private chat: WatchPartyChatDto[] = [];
  private room: WatchPartyRoomDto | null = null;
  private you: string | null = null;
  private clockSamples: { offset: number; rtt: number }[] = [];
  private pingsSent = 0;
  private lastPingAt = -Infinity;
  private lastReportAt = -Infinity;
  private ackedEpoch = 0;
  private readySentEpoch = 0;
  private pendingPausedSeek = false;
  private playback: { positionMs: number | null; advancedAt: number; recovering: boolean } | null = null;
  private playbackRate = 1;
  private lastDriftMs: number | null = null;
  private stallSince: number | null = null;
  private stallReportedEpoch = -1;
  private error: { code: string; message: string } | null = null;
  private closed: string | null = null;
  private autoplayBlocked = false;

  constructor(opts: WatchPartySyncOptions) {
    this.send = (message) => {
      if (this.closed === null) opts.send(message);
    };
    this.media = opts.media;
    this.clock = opts.clock ?? { now: () => Date.now() };
    this.reportIntervalMs = opts.reportIntervalMs ?? 500;
    this.seekToleranceMs = opts.seekToleranceMs ?? 120;
    this.stallGraceMs = opts.stallGraceMs ?? 1200;
    this.onChange = opts.onChange;
  }

  // ---- Clock ---------------------------------------------------------------------------------

  /** Estimated `server_time - local_time`, from the lowest-RTT ping sample. */
  clockOffsetMs(): number | null {
    if (this.clockSamples.length === 0) return null;
    return this.clockSamples.reduce((best, s) => (s.rtt < best.rtt ? s : best)).offset;
  }

  private rttMs(): number | null {
    if (this.clockSamples.length === 0) return null;
    return Math.min(...this.clockSamples.map((s) => s.rtt));
  }

  serverNow(): number {
    return this.clock.now() + (this.clockOffsetMs() ?? 0);
  }

  /** Authoritative room position right now (server projection). */
  expectedPositionMs(): number {
    const s = this.state;
    if (!s) return 0;
    if (s.status !== "playing") return s.position_ms;
    const elapsed = Math.max(0, this.serverNow() - s.anchor_server_time_ms) * s.playback_rate;
    const pos = s.position_ms + elapsed;
    const dur = this.media.durationMs();
    return dur ? Math.min(pos, dur) : pos;
  }

  // ---- Commands ------------------------------------------------------------------------------

  private get isHost(): boolean {
    return this.you !== null && this.state?.host_user_id === this.you;
  }

  private get canControl(): boolean {
    return this.isHost || (this.you !== null && this.state?.control_mode === "open");
  }

  requestPlay(): void {
    if (this.canControl) this.send({ type: "play" });
  }
  requestPause(): void {
    if (this.canControl) this.send({ type: "pause", position_ms: Math.round(this.media.currentTimeMs()) });
  }
  requestSeek(positionMs: number): void {
    if (!this.canControl || !Number.isFinite(positionMs)) return;
    this.send({ type: "seek", position_ms: Math.max(0, Math.round(positionMs)) });
  }
  setControlMode(mode: WatchPartyControlMode): void {
    this.send({ type: "set_control_mode", mode });
  }
  transferHost(userId: string): void {
    this.send({ type: "transfer_host", user_id: userId });
  }
  sendChat(text: string): void {
    const t = text.trim();
    if (t) this.send({ type: "chat", text: t });
  }
  sendReaction(emoji: string): void {
    this.send({ type: "reaction", emoji });
  }
  /** Call from a user gesture after `autoplayBlocked` to start local playback. */
  resumeAfterGesture(): void {
    this.autoplayBlocked = false;
    this.playback = null;
    this.tick();
  }

  snapshot(): WatchPartySnapshot {
    return {
      state: this.state,
      members: this.members,
      chat: this.chat,
      you: this.you,
      room: this.room,
      clockOffsetMs: this.clockOffsetMs(),
      rttMs: this.rttMs(),
      lastDriftMs: this.lastDriftMs,
      playbackRate: this.playbackRate,
      error: this.error,
      closed: this.closed,
      autoplayBlocked: this.autoplayBlocked,
      isHost: this.isHost,
      canControl: this.canControl,
    };
  }

  private emit(): void {
    this.onChange?.(this.snapshot());
  }

  // ---- Server messages -----------------------------------------------------------------------

  handleServerMessage(msg: WatchPartyServerMessage): void {
    if (this.closed !== null) return;
    switch (msg.type) {
      case "welcome":
        this.room = msg.room;
        this.you = msg.you;
        this.members = msg.room.members;
        this.chat = msg.recent_chat;
        this.applyState(msg.room.state);
        break;
      case "pong": {
        const now = this.clock.now();
        const rtt = Math.max(0, now - msg.client_time_ms);
        const offset = msg.server_time_ms - (msg.client_time_ms + rtt / 2);
        this.clockSamples.push({ offset, rtt });
        if (this.clockSamples.length > MAX_CLOCK_SAMPLES) this.clockSamples.shift();
        break;
      }
      case "state":
        this.applyState(msg.state);
        break;
      case "members":
        this.members = msg.members;
        break;
      case "correction":
        if (!this.playback || this.stallSince !== null) break;
        this.lastDriftMs = msg.drift_ms;
        if (msg.hard_seek_to_ms !== null && msg.hard_seek_to_ms !== undefined) {
          // Re-derive the live target locally: the instruction is already `latency` old.
          this.setRate(1);
          this.media.seek(this.expectedPositionMs());
        } else {
          this.setRate(msg.playback_rate);
        }
        break;
      case "chat":
        this.chat = [...this.chat, msg.message].slice(-100);
        break;
      case "error":
        this.error = { code: msg.code, message: msg.message };
        break;
      case "closed":
        this.close(msg.reason);
        return;
    }
    this.tick();
    this.emit();
  }

  close(reason: string): void {
    if (this.closed !== null) return;
    this.closed = reason;
    this.playback = null;
    this.room = null;
    this.you = null;
    this.state = null;
    this.members = [];
    this.chat = [];
    this.error = null;
    this.autoplayBlocked = false;
    this.media.pause();
    this.playbackRate = 1;
    this.media.setRate(1);
    this.emit();
  }

  private setRate(rate: number): void {
    const r = Number.isFinite(rate) && rate > 0 ? rate : 1;
    if (r !== this.playbackRate) {
      this.playbackRate = r;
      this.media.setRate(r);
    }
  }

  private seekIfFar(targetMs: number, toleranceMs = this.seekToleranceMs): boolean {
    if (Math.abs(this.media.currentTimeMs() - targetMs) <= toleranceMs) return false;
    this.media.seek(targetMs);
    return true;
  }

  private applyState(state: WatchPartyStateDto): void {
    if (this.state && state.version <= this.state.version) {
      if (state.version === this.state.version && this.state.status === "buffering") {
        this.state = { ...this.state, waiting_for: state.waiting_for };
      }
      return;
    }
    const previous = this.state;
    this.state = state;
    if (
      this.error?.code === "storage_error" && previous &&
      (previous.control_mode !== state.control_mode || previous.host_user_id !== state.host_user_id)
    ) {
      this.error = null;
    }
    this.pendingPausedSeek = false;
    if (state.status !== "playing" || state.barrier_epoch !== previous?.barrier_epoch) {
      this.playback = null;
      this.stallSince = null;
    }
    switch (state.status) {
      case "buffering":
        this.setRate(1);
        if (!this.media.paused()) this.media.pause();
        if (state.barrier_epoch > this.ackedEpoch) {
          this.ackedEpoch = state.barrier_epoch;
          this.media.seek(state.position_ms);
        }
        break;
      case "playing":
        // Start is handled by tick() at the anchor instant.
        break;
      default:
        this.setRate(1);
        if (!this.media.paused()) this.media.pause();
        this.pendingPausedSeek = !this.media.canPlayThrough();
        this.seekIfFar(state.position_ms, 40);
        break;
    }
  }

  // ---- Periodic driver (call every ~50–100 ms) -------------------------------------------------

  tick(): void {
    if (this.closed !== null) return;
    const now = this.clock.now();

    // Clock sync: a quick burst on join, faster refreshes while our best RTT is still poor
    // (e.g. a member who joined on a congested link that later recovers), then a slow refresh.
    const bestRtt = this.rttMs();
    const pingEvery =
      this.pingsSent < PING_BURST ? 120 : bestRtt === null || bestRtt > 250 ? 400 : 5000;
    if (now - this.lastPingAt >= pingEvery) {
      this.lastPingAt = now;
      this.pingsSent += 1;
      this.send({ type: "ping", client_time_ms: now });
    }

    const s = this.state;
    if (!s) return;

    if (this.pendingPausedSeek && this.media.canPlayThrough()) {
      this.pendingPausedSeek = false;
      this.seekIfFar(s.position_ms, 40);
    }

    if (s.status === "buffering") {
      if (this.readySentEpoch < s.barrier_epoch && this.media.canPlayThrough()) {
        if (Math.abs(this.media.currentTimeMs() - s.position_ms) <= 250) {
          this.readySentEpoch = s.barrier_epoch;
          // Refresh clock offset right as we clear a barrier so any earlier congestion doesn't
          // skew the shared anchor instant.
          if (bestRtt === null || bestRtt > 150) {
            this.lastPingAt = now;
            this.pingsSent += 1;
            this.send({ type: "ping", client_time_ms: now });
          }
          this.send({ type: "buffer_state", epoch: s.barrier_epoch, ready: true, position_ms: Math.round(this.media.currentTimeMs()) });
        } else {
          // The barrier seek was lost (e.g. issued before the media loaded): retry it.
          this.media.seek(s.position_ms);
        }
      }
      return;
    }

    if (s.status !== "playing" || this.clockOffsetMs() === null) return;
    const serverNow = this.serverNow();
    if (serverNow < s.anchor_server_time_ms) {
      // Waiting for the shared start instant: hold the barrier frame.
      this.playback = null;
      this.stallSince = null;
      if (!this.media.paused()) this.media.pause();
      this.seekIfFar(s.position_ms, 40);
      return;
    }

    if (!this.playback) {
      // Late joiner / media still loading: wait until data is available at the live position.
      if (this.autoplayBlocked || !this.media.canPlayThrough()) return;
      this.seekIfFar(this.expectedPositionMs());
      this.setRate(1);
      const attempt = { positionMs: this.media.currentTimeMs(), advancedAt: now, recovering: false };
      this.playback = attempt;
      if (this.media.paused()) {
        void this.media.play().catch((err: unknown) => {
          if (this.playback !== attempt) return;
          if (err instanceof Error && err.name === "NotAllowedError") {
            this.autoplayBlocked = true;
            this.playback = null;
            this.stallSince = null;
            this.emit();
          }
        });
      }
    }

    const position = this.media.currentTimeMs();
    const waiting = this.media.paused() || this.media.isStalled();
    const moved = position !== this.playback.positionMs;
    const frozen = !moved && now - this.playback.advancedAt >= Math.min(FROZEN_CLOCK_MS, this.stallGraceMs);
    if (waiting || frozen) {
      this.stallSince ??= frozen ? this.playback.advancedAt : now;
      if (waiting && !this.playback.recovering) this.playback.positionMs = null;
      if (now - this.stallSince >= this.stallGraceMs && this.stallReportedEpoch !== s.barrier_epoch) {
        this.stallReportedEpoch = s.barrier_epoch;
        this.send({ type: "buffer_state", epoch: s.barrier_epoch, ready: false, position_ms: Math.round(position) });
      }
      return;
    }
    if (moved) {
      // A stall shorter than the grace never re-barriers the room, but it leaves us behind by
      // its length; jump back to the live position once frames move again.
      if (!this.playback.recovering && this.stallSince !== null && this.stallReportedEpoch !== s.barrier_epoch) {
        this.setRate(1);
        this.playback.recovering = this.seekIfFar(this.expectedPositionMs());
      } else {
        this.playback.recovering = false;
      }
      this.stallSince = null;
      this.playback.positionMs = this.media.currentTimeMs();
      this.playback.advancedAt = now;
    }

    if (now - this.lastReportAt >= this.reportIntervalMs) {
      this.lastReportAt = now;
      this.send({
        type: "report",
        position_ms: Math.round(this.media.currentTimeMs()),
        playing: true,
        playback_rate: this.playbackRate,
        sampled_server_time_ms: Math.round(serverNow),
      });
    }
  }

  /** Notify the server that local playback reached the end of the media. */
  notifyEnded(): void {
    this.send({ type: "ended" });
  }
}

/** Adapts an `HTMLMediaElement` to {@link SyncMedia}. */
export function htmlMediaAdapter(el: HTMLMediaElement): SyncMedia {
  return {
    currentTimeMs: () => mediaPositionMs(el),
    paused: () => el.paused,
    play: () => el.play(),
    pause: () => el.pause(),
    seek: (ms) => seekMediaMs(el, ms),
    setRate: (rate) => {
      el.playbackRate = rate;
    },
    // HAVE_FUTURE_DATA (3) or better, and not mid-seek.
    canPlayThrough: () => el.readyState >= 3 && !el.seeking,
    isStalled: () => !el.paused && !el.ended && (el.readyState < 3 || el.seeking),
    durationMs: () => mediaDurationMs(el),
  };
}
