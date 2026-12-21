import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { SkipForward } from "lucide-react";
import type { MediaMarkerDto, PlaybackPreferencesDto } from "@prism/api-client";
import { mediaPositionMs, seekMediaMs, type PlayerEngine } from "@prism/player";
import { Button, Checkbox } from "@prism/ui";
import { queryKeys, usePlaybackPreferences as usePlaybackPreferencesQuery } from "../lib/queries";
import { prismClient } from "../lib/store";

/** Marker types that get a skip button, in priority order when ranges overlap. */
type Skippable = MediaMarkerDto["marker_type"];
const SKIPPABLE: readonly Skippable[] = ["recap", "intro", "credits", "preview"];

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
    const marker = markers.find((candidate) => candidate.marker_type === type);
    if (marker && positionMs >= marker.start_ms && positionMs < marker.end_ms - END_GUARD_MS) return marker;
  }
  return null;
}

interface SkipMarkerOverlayProps {
  player: HTMLVideoElement | PlayerEngine | null;
  markers: MediaMarkerDto[];
  autoSkipIntro: boolean;
  autoSkipCredits: boolean;
}

function focusOnTv(button: HTMLButtonElement | null) {
  if (document.documentElement.dataset.tv === "true") button?.focus();
}

/** Skip Intro / Credits (and Recap / Preview) buttons over the video, plus optional auto-skip. */
export function SkipMarkerOverlay({ player, markers, autoSkipIntro, autoSkipCredits }: SkipMarkerOverlayProps) {
  const [current, setCurrent] = useState<MediaMarkerDto | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // Each range auto-skips at most once per playback, so seeking back into it lets the viewer watch.
  const autoSkipped = useRef(new Set<Skippable>());

  const skip = useCallback(async (marker: MediaMarkerDto, automatic: boolean) => {
    if (!player) return;
    try {
      if (player instanceof HTMLVideoElement) {
        seekMediaMs(player, marker.end_ms);
        if (automatic) player.dataset.autoSkipped = [...autoSkipped.current].join(",");
      } else {
        await player.seek(marker.end_ms);
      }
      if (automatic) setNotice(marker.marker_type === "intro" ? "Skipped intro" : "Skipped credits");
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error));
    }
  }, [player]);

  useEffect(() => {
    setCurrent(null);
    if (!player || markers.length === 0) return;
    const onPosition = (positionMs: number) => {
      const marker = activeMarker(markers, positionMs);
      setCurrent(marker);
      const auto = (marker?.marker_type === "intro" && autoSkipIntro) ||
        (marker?.marker_type === "credits" && autoSkipCredits);
      if (marker && auto && !autoSkipped.current.has(marker.marker_type)) {
        autoSkipped.current.add(marker.marker_type);
        void skip(marker, true);
      }
    };
    if (!(player instanceof HTMLVideoElement)) {
      return player.subscribe((event) => {
        if (event.kind === "position") onPosition(event.positionMs);
      });
    }
    const onTime = () => {
      if (player.readyState >= 1 && !player.seeking) onPosition(mediaPositionMs(player));
    };
    onTime();
    player.addEventListener("loadeddata", onTime);
    player.addEventListener("timeupdate", onTime);
    player.addEventListener("seeked", onTime);
    return () => {
      player.removeEventListener("loadeddata", onTime);
      player.removeEventListener("timeupdate", onTime);
      player.removeEventListener("seeked", onTime);
    };
  }, [player, markers, autoSkipIntro, autoSkipCredits, skip]);

  useEffect(() => {
    if (!notice) return;
    const t = window.setTimeout(() => setNotice(null), 3000);
    return () => window.clearTimeout(t);
  }, [notice]);

  if (!player) return null;
  return (
    <>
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
          ref={focusOnTv}
          size="sm"
          className="pointer-events-auto shadow-lg focus-visible:scale-105 focus-visible:ring-4 focus-visible:ring-white"
          data-testid={`skip-${current.marker_type}-btn`}
          data-target-ms={current.end_ms}
          data-source={current.source}
          onClick={() => void skip(current, false)}
        >
          <SkipForward className="h-4 w-4" />
          {LABEL[current.marker_type]}
        </Button>
      )}
    </>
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
