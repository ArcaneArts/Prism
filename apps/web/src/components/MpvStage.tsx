import { useEffect, useState } from "react";
import { Loader2, Pause, Play, Volume2, X } from "lucide-react";
import { findTrickplayCue, type PlayerEngine, type PlayerTrack, type TrickplayCue } from "@prism/player";
import { Button, Select } from "@prism/ui";
import { TrickplayThumb } from "./TrickplayPreview";

const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2];

function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

function trackLabel(t: PlayerTrack): string {
  const parts = [t.title, t.lang?.toUpperCase(), t.codec].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : `Track ${t.id}`;
}

/**
 * The page side of the mpv engine. mpv draws into a native view under the webview, so this
 * stage stays transparent and only carries the transport controls.
 */
export function MpvStage({
  engine,
  trickplayCues = [],
}: {
  engine: PlayerEngine;
  trickplayCues?: readonly TrickplayCue[];
}) {
  const [positionMs, setPositionMs] = useState(0);
  const [durationMs, setDurationMs] = useState(0);
  const [paused, setPaused] = useState(false);
  const [buffering, setBuffering] = useState(false);
  const [ended, setEnded] = useState(false);
  const [tracks, setTracks] = useState<readonly PlayerTrack[]>([]);
  const [rate, setRate] = useState(1);
  const [volume, setVolume] = useState(1);
  const [scrubMs, setScrubMs] = useState<number | null>(null);
  const [hoverSeek, setHoverSeek] = useState<{ pct: number; timeMs: number } | null>(null);
  // mpv keeps playing after a non-fatal error (a sidecar it couldn't read): say what happened.
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(
    () =>
      engine.subscribe((evt) => {
        switch (evt.kind) {
          case "position":
            setPositionMs(evt.positionMs);
            setEnded(false);
            break;
          case "duration":
            setDurationMs(evt.durationMs);
            break;
          case "paused":
            setPaused(evt.paused);
            break;
          case "buffering":
            setBuffering(evt.buffering);
            break;
          case "tracks":
            setTracks(evt.tracks);
            break;
          case "eof":
            setEnded(true);
            setPaused(true);
            break;
          case "error":
            setNotice(evt.message);
            break;
        }
      }),
    [engine],
  );

  const toggle = () => {
    if (ended) {
      setEnded(false);
      void engine.seek(0).then(() => engine.play());
    } else if (paused) {
      void engine.play();
    } else {
      void engine.pause();
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== " " || (e.target instanceof HTMLElement && e.target.closest("input, select, textarea"))) return;
      e.preventDefault();
      toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const audio = tracks.filter((t) => t.trackType === "audio");
  const subs = tracks.filter((t) => t.trackType === "sub");
  const shownMs = scrubMs ?? positionMs;
  const previewMs = hoverSeek?.timeMs ?? scrubMs;
  const previewPct =
    hoverSeek?.pct ?? (scrubMs !== null && durationMs > 0 ? scrubMs / durationMs : null);
  const previewCue =
    previewMs !== null && trickplayCues.length > 0 ? findTrickplayCue(trickplayCues, previewMs) : null;

  return (
    <div className="absolute inset-0 flex flex-col justify-end" data-testid="mpv-stage" data-duration-ms={durationMs} data-position-ms={positionMs}>
      {buffering && (
        <div className="absolute inset-0 grid place-items-center pointer-events-none">
          <Loader2 className="size-10 animate-spin text-white/80" />
        </div>
      )}
      {notice && (
        <div
          role="status"
          className="prism-fade-in mx-4 flex items-start gap-2 self-start rounded-lg bg-black/70 px-3 py-2 text-xs text-white/85 backdrop-blur-md"
          data-testid="mpv-notice"
        >
          <span className="min-w-0 break-words">{notice}</span>
          <button type="button" className="shrink-0 text-white/60 hover:text-white" onClick={() => setNotice(null)} aria-label="Dismiss">
            <X className="size-3.5" />
          </button>
        </div>
      )}
      <div className="m-4 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl bg-black/70 px-3 py-2 text-white backdrop-blur-md">
        <Button variant="ghost" size="icon" onClick={toggle} aria-label={paused ? "Play" : "Pause"} data-testid="mpv-play-toggle">
          {paused ? <Play className="size-5" /> : <Pause className="size-5" />}
        </Button>
        <span className="text-xs tabular-nums text-white/80" data-testid="mpv-time">
          {clock(shownMs)} / {clock(durationMs)}
        </span>
        <div className="relative flex min-w-32 flex-1 items-center">
          {previewCue && previewMs !== null && previewPct !== null && (
            <TrickplayThumb cue={previewCue} timeMs={previewMs} pct={previewPct} />
          )}
          <input
            type="range"
            aria-label="Position"
            className="w-full accent-white"
            min={0}
            max={Math.max(1, durationMs)}
            step={1000}
            value={Math.min(shownMs, durationMs)}
            onPointerMove={(e) => {
              if (durationMs <= 0) return;
              const rect = e.currentTarget.getBoundingClientRect();
              if (rect.width <= 0) return;
              const pct = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
              setHoverSeek({ pct, timeMs: pct * durationMs });
            }}
            onPointerLeave={() => setHoverSeek(null)}
            onChange={(e) => setScrubMs(Number(e.target.value))}
            onPointerUp={() => {
              if (scrubMs !== null) void engine.seek(scrubMs);
              setScrubMs(null);
            }}
            onKeyUp={() => {
              if (scrubMs !== null) void engine.seek(scrubMs);
              setScrubMs(null);
            }}
            data-testid="mpv-seek"
          />
        </div>
        {audio.length > 1 && (
          <Select
            compact
            aria-label="Audio"
            className="w-auto"
            value={String(audio.find((t) => t.selected)?.id ?? "")}
            onChange={(e) => void engine.setAudioTrack(Number(e.target.value))}
            data-testid="mpv-audio-select"
          >
            {audio.map((t) => (
              <option key={t.id} value={t.id}>
                {trackLabel(t)}
              </option>
            ))}
          </Select>
        )}
        {subs.length > 0 && (
          <Select
            compact
            aria-label="Subtitles"
            className="w-auto"
            value={String(subs.find((t) => t.selected)?.id ?? "off")}
            onChange={(e) => void engine.setSubtitleTrack(e.target.value === "off" ? null : Number(e.target.value))}
            data-testid="mpv-subtitle-select"
          >
            <option value="off">Subtitles off</option>
            {subs.map((t) => (
              <option key={t.id} value={t.id}>
                {trackLabel(t)}
              </option>
            ))}
          </Select>
        )}
        <Select
          compact
          aria-label="Speed"
          className="w-auto"
          value={String(rate)}
          onChange={(e) => {
            const next = Number(e.target.value);
            setRate(next);
            void engine.setRate(next);
          }}
          data-testid="mpv-rate-select"
        >
          {RATES.map((r) => (
            <option key={r} value={r}>
              {r}×
            </option>
          ))}
        </Select>
        <label className="flex items-center gap-1.5">
          <Volume2 className="size-4 text-white/80" />
          <input
            type="range"
            aria-label="Volume"
            className="w-20 accent-white"
            min={0}
            max={1}
            step={0.05}
            value={volume}
            onChange={(e) => {
              const next = Number(e.target.value);
              setVolume(next);
              void engine.setVolume(next);
            }}
            data-testid="mpv-volume"
          />
        </label>
      </div>
    </div>
  );
}

/** mpv failed to load, so the player went back to HTML5: say so, with the loader's own words. */
export function MpvFallbackNotice({ error, onDismiss }: { error: string; onDismiss: () => void }) {
  return (
    <div
      role="status"
      className="prism-fade-in absolute inset-x-4 top-4 z-10 mx-auto flex max-w-2xl items-start gap-3 rounded-xl bg-zinc-900/85 p-3 text-sm text-white backdrop-blur-md"
      data-testid="mpv-fallback-notice"
    >
      <div className="min-w-0 flex-1">
        <p className="font-medium">mpv didn't start, so this is playing with HTML5.</p>
        <p className="mt-1 select-text break-words font-mono text-xs text-white/70" data-testid="mpv-fallback-error">
          {error}
        </p>
      </div>
      <Button variant="ghost" size="icon" onClick={onDismiss} aria-label="Dismiss">
        <X className="size-4" />
      </Button>
    </div>
  );
}
