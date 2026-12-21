import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { SkipForward } from "lucide-react";
import type { MediaMarkerDto, PlaybackPreferencesDto } from "@prism/api-client";
import { mediaPositionMs, seekMediaMs } from "@prism/player";
import { Button, Checkbox } from "@prism/ui";
import { queryKeys, usePlaybackPreferences as usePlaybackPreferencesQuery } from "../lib/queries";
import { prismClient } from "../lib/store";

/** Marker types that get a skip button, in priority order when ranges overlap. */
const SKIPPABLE = ["recap", "intro", "credits", "preview"] as const;
type Skippable = (typeof SKIPPABLE)[number];

const LABEL: Record<Skippable, string> = {
  recap: "Skip Recap",
  intro: "Skip Intro",
  credits: "Skip Credits",
  preview: "Skip Preview",
};

/** The button hides this close to the end of a range (nothing left worth skipping). */
const END_GUARD_MS = 750;

const DEFAULT_PREFS: PlaybackPreferencesDto = { auto_skip_intro: false, auto_skip_credits: false, normalization: "track" };

export function usePlaybackPreferences() {
  const qc = useQueryClient();
  const query = usePlaybackPreferencesQuery();
  const update = async (patch: Partial<PlaybackPreferencesDto>) => {
    const previous = query.data ?? DEFAULT_PREFS;
    const next = { ...previous, ...patch };
    // Optimistic: the toggle flips immediately; a failed save restores the previous value.
    qc.setQueryData(queryKeys.playbackPreferences(), next);
    try {
      qc.setQueryData(queryKeys.playbackPreferences(), await prismClient.setPlaybackPreferences(next));
    } catch (err) {
      qc.setQueryData(queryKeys.playbackPreferences(), previous);
      throw err;
    }
  };
  return { prefs: query.data ?? null, update };
}

export function activeMarker(markers: MediaMarkerDto[], positionMs: number): MediaMarkerDto | null {
  for (const type of SKIPPABLE) {
    const m = markers.find((x) => x.marker_type === type);
    if (m && positionMs >= m.start_ms && positionMs < m.end_ms - END_GUARD_MS) return m;
  }
  return null;
}

interface SkipMarkerOverlayProps {
  video: HTMLVideoElement | null;
  markers: MediaMarkerDto[];
  /** Watch Party members follow the room clock; local skips would desync them. */
  disabled: boolean;
  autoSkipIntro: boolean;
  autoSkipCredits: boolean;
}

/** Skip Intro / Credits (and Recap / Preview) buttons over the video, plus optional auto-skip. */
export function SkipMarkerOverlay({ video, markers, disabled, autoSkipIntro, autoSkipCredits }: SkipMarkerOverlayProps) {
  const [current, setCurrent] = useState<MediaMarkerDto | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // Each range auto-skips at most once per playback, so seeking back into it lets the viewer watch.
  const autoSkipped = useRef(new Set<string>());

  useEffect(() => {
    if (!video || disabled || markers.length === 0) {
      setCurrent(null);
      return;
    }
    const onTime = () => {
      const pos = mediaPositionMs(video);
      const m = activeMarker(markers, pos);
      const auto =
        m && ((m.marker_type === "intro" && autoSkipIntro) || (m.marker_type === "credits" && autoSkipCredits));
      if (m && auto && !autoSkipped.current.has(m.marker_type)) {
        autoSkipped.current.add(m.marker_type);
        seekMediaMs(video, m.end_ms);
        video.dataset.autoSkipped = [...autoSkipped.current].join(",");
        setNotice(m.marker_type === "intro" ? "Skipped intro" : "Skipped credits");
        setCurrent(null);
        return;
      }
      setCurrent((prev) => (prev?.marker_type === m?.marker_type ? prev : m));
    };
    onTime();
    video.addEventListener("timeupdate", onTime);
    video.addEventListener("seeked", onTime);
    return () => {
      video.removeEventListener("timeupdate", onTime);
      video.removeEventListener("seeked", onTime);
    };
  }, [video, markers, disabled, autoSkipIntro, autoSkipCredits]);

  useEffect(() => {
    if (!notice) return;
    const t = window.setTimeout(() => setNotice(null), 3000);
    return () => window.clearTimeout(t);
  }, [notice]);

  if (disabled) return null;
  return (
    <div className="pointer-events-none absolute bottom-16 right-8 flex flex-col items-end gap-2">
      {notice && (
        <div
          className="rounded-md bg-black/80 px-3 py-1.5 text-xs text-zinc-200 shadow"
          data-testid="auto-skip-notice"
          role="status"
        >
          {notice}
        </div>
      )}
      {current && (
        <Button
          ref={(el) => {
            if (el && document.documentElement.dataset.tv === "true") {
              el.focus();
            }
          }}
          size="sm"
          className="pointer-events-auto shadow-lg focus-visible:scale-105 focus-visible:ring-4 focus-visible:ring-white"
          data-testid={`skip-${current.marker_type}-btn`}
          data-target-ms={current.end_ms}
          data-source={current.source}
          onClick={() => {
            if (!video) return;
            seekMediaMs(video, current.end_ms);
            setCurrent(null);
          }}
        >
          <SkipForward className="h-4 w-4" />
          {LABEL[current.marker_type as Skippable]}
        </Button>
      )}
    </div>
  );
}

interface AutoSkipTogglesProps {
  prefs: PlaybackPreferencesDto | null;
  onChange: (patch: Partial<PlaybackPreferencesDto>) => Promise<void>;
}

export function AutoSkipToggles({ prefs, onChange }: AutoSkipTogglesProps) {
  const [busy, setBusy] = useState(false);
  const toggle = (key: "auto_skip_intro" | "auto_skip_credits", label: string, testId: string) => (
    <Checkbox
        className="select-none text-xs text-zinc-300"
        label={label}
        checked={prefs?.[key] ?? false}
        disabled={!prefs}
        aria-busy={busy}
        data-testid={testId}
        onChange={async (e) => {
          setBusy(true);
          try {
            await onChange({ [key]: e.target.checked });
          } catch {
            // The optimistic value was already rolled back.
          } finally {
            setBusy(false);
          }
        }}
      />
  );
  return (
    <div className="flex items-center gap-3" data-testid="auto-skip-settings">
      {toggle("auto_skip_intro", "Auto-skip intro", "auto-skip-intro-toggle")}
      {toggle("auto_skip_credits", "Auto-skip credits", "auto-skip-credits-toggle")}
    </div>
  );
}
