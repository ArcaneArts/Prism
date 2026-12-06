import { AudioWaveform, Moon } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import type { PlaybackPreferencesDto } from "@prism/api-client";
import { Button, Select } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { queryKeys, useAppMutation } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import type { PlayerEngine } from "./usePlayerEngine";

const SPEED_OPTIONS = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

const DEFAULT_PREFS: PlaybackPreferencesDto = { auto_skip_intro: false, auto_skip_credits: false, normalization: "track" };

/**
 * Loudness normalization, speed (persisted per audiobook/podcast), skip silence and sleep timer
 * for the now-playing sheet. A fragment, so the controls share the sheet's row with the Cast
 * buttons instead of wrapping as one block.
 */
export function PlaybackSettings({ engine }: { engine: PlayerEngine }) {
  const {
    playbackRate,
    setPlaybackRate,
    skipSilence,
    setSkipSilence,
    sleepTimerEndAt,
    setSleepTimerMinutes,
    sleepEndOfChapter,
    setSleepEndOfChapter,
    chapters,
  } = useAudioStore();
  const qc = useQueryClient();
  const savePrefs = useAppMutation({
    mutationFn: (normalization: string) =>
      prismClient.setPlaybackPreferences({ ...(engine.preferences ?? DEFAULT_PREFS), normalization }),
    onSuccess: (saved) => {
      qc.setQueryData(queryKeys.playbackPreferences(), saved);
    },
  });
  const saveItemPrefs = useAppMutation({
    mutationFn: (patch: { itemId: string; playback_rate: number | null; skip_silence: boolean | null }) =>
      prismClient.setItemPrefs(patch.itemId, {
        playback_rate: patch.playback_rate,
        skip_silence: patch.skip_silence,
      }),
  });
  const { loudness, gainDb, currentItem, isSpokenWord, skippingSilence } = engine;

  return (
    <>
      <Select
        compact
        quiet
        aria-label="Loudness normalization"
        value={engine.normalizationMode}
        onChange={(e) => savePrefs.mutate(e.target.value)}
        className="w-auto"
        data-testid="normalization-select"
        title={loudness ? `${loudness.method === "r128" ? "EBU R128" : "ReplayGain"}: ${gainDb} dB` : "No loudness data"}
      >
        <option value="track">Normalize: Track</option>
        <option value="album">Normalize: Album</option>
        <option value="off">Normalize: Off</option>
      </Select>
      <Select
        compact
        quiet
        aria-label="Playback speed"
        value={playbackRate}
        onChange={(e) => {
          const next = parseFloat(e.target.value);
          setPlaybackRate(next);
          if (isSpokenWord && currentItem) {
            saveItemPrefs.mutate({ itemId: currentItem.id, playback_rate: next, skip_silence: null });
          }
        }}
        className="w-auto"
        data-testid="audio-speed-select"
      >
        {SPEED_OPTIONS.map((sp) => (
          <option key={sp} value={sp}>
            {sp}x speed
          </option>
        ))}
      </Select>
      {isSpokenWord && (
        <Button
          size="sm"
          variant={skipSilence ? "default" : "outline"}
          aria-pressed={skipSilence}
          data-skipping={skippingSilence ? "true" : "false"}
          onClick={() => {
            const next = !skipSilence;
            setSkipSilence(next);
            if (currentItem) {
              saveItemPrefs.mutate({ itemId: currentItem.id, playback_rate: null, skip_silence: next });
            }
          }}
          data-testid="skip-silence-btn"
        >
          <AudioWaveform className="h-3.5 w-3.5" />
          Skip silence
        </Button>
      )}
      <Button
        size="sm"
        variant={sleepTimerEndAt ? "default" : "outline"}
        onClick={() => setSleepTimerMinutes(sleepTimerEndAt ? null : 15)}
        data-testid="sleep-timer-btn"
      >
        <Moon className="h-3.5 w-3.5" />
        {sleepTimerEndAt ? "Sleep in 15m" : "Sleep 15m"}
      </Button>
      {chapters.length > 0 && (
        <Button size="sm" variant={sleepEndOfChapter ? "default" : "outline"} onClick={() => setSleepEndOfChapter(!sleepEndOfChapter)}>
          End of chapter
        </Button>
      )}
    </>
  );
}
