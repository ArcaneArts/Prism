import { useEffect, useMemo, useState } from "react";
import { Loader2, Pause, Play, Volume2, X } from "lucide-react";
import { type PlayerEngine, type PlayerTrack, type TrickplayCue } from "@prism/player";
import { Button, Scrubber, Select, clockLabel, type ScrubMark } from "@prism/ui";
import { trickplayPreview } from "./TrickplayPreview";

const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2];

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
  converted,
  onAudioSelected,
  onSubtitleSelected,
  trickplayCues = [],
  marks = [],
}: {
  engine: PlayerEngine;
  converted: boolean;
  onAudioSelected: (language: string | null | undefined) => void;
  onSubtitleSelected: (language: string | null | undefined) => void;
  trickplayCues?: readonly TrickplayCue[];
  /** Intro and credits, ticked on the bar. */
  marks?: readonly ScrubMark[];
}) {
  const [positionMs, setPositionMs] = useState(0);
  const [durationMs, setDurationMs] = useState(0);
  const [paused, setPaused] = useState(false);
  const [buffering, setBuffering] = useState(false);
  const [tracks, setTracks] = useState<readonly PlayerTrack[]>([]);
  const [rate, setRate] = useState(1);
  const [volume, setVolume] = useState(1);
  const [scrubMs, setScrubMs] = useState<number | null>(null);
  // mpv keeps playing after a non-fatal error (a sidecar it couldn't read): say what happened.
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(
    () =>
      engine.subscribe((evt) => {
        switch (evt.kind) {
          case "position":
            setPositionMs(evt.positionMs);
            break;
          case "duration":
            setDurationMs(evt.durationMs);
            break;
          case "paused":
            setPaused(evt.paused);
            break;
          case "rate":
            setRate(evt.rate);
            break;
          case "buffering":
            setBuffering(evt.buffering);
            break;
          case "tracks":
            setTracks(evt.tracks);
            break;
          case "eof":
            setPaused(true);
            break;
          case "error":
            setNotice(evt.message);
            break;
        }
      }),
    [engine],
  );

  const showError = (error: unknown) => setNotice(error instanceof Error ? error.message : String(error));
  const toggle = () => void (paused ? engine.play() : engine.pause()).catch(showError);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== " " || (e.target instanceof HTMLElement && e.target.closest("input, select, textarea, button"))) return;
      e.preventDefault();
      toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const audio = tracks.filter((t) => t.trackType === "audio");
  const subs = tracks.filter((t) => t.trackType === "sub");
  const shownMs = scrubMs ?? positionMs;
  const preview = useMemo(() => trickplayPreview(trickplayCues), [trickplayCues]);

  return (
    <div className="flex flex-col" data-testid="mpv-stage" data-duration-ms={durationMs} data-position-ms={positionMs}>
      {buffering && (
        <div className="absolute inset-0 grid place-items-center pointer-events-none">
          <Loader2 className="size-10 animate-spin text-white/80" />
        </div>
      )}
      {notice && (
        <div
          role="status"
          className="prism-fade-in pointer-events-auto mx-4 flex items-start gap-2 self-start rounded-lg bg-black/70 px-3 py-2 text-xs text-white/85 backdrop-blur-md"
          data-testid="mpv-notice"
        >
          <span className="min-w-0 break-words">{notice}</span>
          <button type="button" className="shrink-0 text-white/60 hover:text-white" onClick={() => setNotice(null)} aria-label="Dismiss">
            <X className="size-3.5" />
          </button>
        </div>
      )}
      <div className="pointer-events-auto m-4 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl bg-black/70 px-3 py-2 text-white backdrop-blur-md [&_select]:text-foreground">
        <Button variant="ghost" size="icon" onClick={toggle} aria-label={paused ? "Play" : "Pause"} data-testid="mpv-play-toggle">
          {paused ? <Play className="size-5" /> : <Pause className="size-5" />}
        </Button>
        <span className="text-xs tabular-nums text-white/80" data-testid="mpv-time">
          {clockLabel(shownMs)} / {clockLabel(durationMs)}
        </span>
        <div className="relative flex min-w-32 flex-1 items-center">
          <Scrubber
            variant="overlay"
            label="Position"
            positionMs={positionMs}
            durationMs={durationMs}
            marks={marks}
            renderPreview={preview}
            onScrub={setScrubMs}
            onSeek={(ms) => {
              setPositionMs(ms);
              void engine.seek(ms).catch(showError);
            }}
            data-testid="mpv-seek"
          />
        </div>
        {!converted && audio.length > 1 && (
          <Select
            compact
            aria-label="Audio"
            className="w-auto"
            value={String(audio.find((t) => t.selected)?.id ?? "")}
            onChange={(event) => {
              const track = audio.find(candidate => candidate.id === Number(event.target.value));
              if (!track) return;
              void engine.setAudioTrack(track.id).then(() => onAudioSelected(track.lang))
                .catch(() => setNotice("Could not switch audio tracks."));
            }}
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
            onChange={(event) => {
              const id = event.target.value === "off" ? null : Number(event.target.value);
              const language = id === null ? "off" : subs.find(track => track.id === id)?.lang;
              void engine.setSubtitleTrack(id).then(() => onSubtitleSelected(language))
                .catch(() => setNotice("Could not switch subtitles."));
            }}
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
          onChange={(event) => void engine.setRate(Number(event.target.value))}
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
        <p className="font-medium">mpv couldn't play this video. Switched to HTML5.</p>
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
