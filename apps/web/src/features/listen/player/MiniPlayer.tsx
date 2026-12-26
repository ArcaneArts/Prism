import { ChevronDown } from "lucide-react";
import { BarBlur, IconButton, useArtworkAccent, useContentBelow, useEscape } from "@prism/ui";
import { useAccentVars } from "../../../lib/accentFade";
import { useAudioStore } from "../../../lib/audioStore";
import { useDetailStore } from "../../../lib/detailStore";
import { useMediaQuery } from "../../../lib/navigation";
import { MiniBar, MINI_BAR_HEIGHT } from "./MiniBar";
import { NowPlayingSheet } from "./NowPlayingSheet";
import { queueCoverUrl, usePlayerEngine } from "./usePlayerEngine";

/**
 * The app-wide audio player: the `<audio>` elements driven by {@link usePlayerEngine} inside a
 * single persistent bottom bar sharing the top bar's neutral {@link BarBlur} glass. Expanding
 * grows the bar upward, shifting the top edge blur up to show larger artwork and details, while
 * the scrub bar, play button, and active states follow the artwork's accent color (or Music green).
 */
export function MiniPlayer({ videoActive }: { videoActive: boolean }) {
  const engine = usePlayerEngine({ videoActive });
  const expanded = useAudioStore((s) => s.expanded);
  const setExpanded = useAudioStore((s) => s.setExpanded);
  const contentBelow = useContentBelow();
  // Over a detail page the window is already the artwork's color: the bar (and the expanded
  // player) only blurs.
  const onDetail = useDetailStore((s) => s.stack.length > 0);
  const item = engine.currentItem;
  const coverUrl = item ? queueCoverUrl(item) : null;
  const accent = useArtworkAccent(coverUrl) ?? { color: "#1ed760", on: "#04140b" };
  // The bar and Now Playing take the artwork's color, crossfading when the song changes.
  const accentRef = useAccentVars(accent);
  // Phones open Now Playing over the whole screen, tab bar included, without the bar under it.
  const phone = useMediaQuery("(max-width: 639px)");

  useEscape(expanded && !videoActive, () => setExpanded(false));

  if (!item) return null;

  return (
    <>
      {engine.playerNodes.map((ref, index) => index === engine.activePlayer
        ? <audio key={index} ref={ref} data-testid="prism-audio-element" {...engine.audioProps} />
        : <audio key={index} ref={ref} data-testid="prism-audio-next" />)}
      {expanded && phone ? (
        <div
          ref={accentRef}
          inert={videoActive}
          className="fixed inset-0 z-[45] flex flex-col bg-background"
          data-testid="mini-player"
          data-expanded="true"
        >
          {/* The artwork's color, washed down from the top. */}
          <div
            aria-hidden
            className="pointer-events-none absolute inset-x-0 top-0 h-[70%] bg-gradient-to-b from-[color-mix(in_oklab,var(--accent)_32%,transparent)] to-transparent"
          />
          <div className="relative flex h-14 shrink-0 items-center px-2" style={{ marginTop: "var(--app-inset-top)" }}>
            <IconButton icon={ChevronDown} label="Close Now Playing" onClick={() => setExpanded(false)} data-testid="now-playing-collapse" />
            <span className="flex-1 pr-9 text-center text-xs font-semibold uppercase tracking-[0.16em] text-muted-foreground">
              Now playing
            </span>
          </div>
          <NowPlayingSheet engine={engine} coverUrl={coverUrl} fill />
        </div>
      ) : (
        <div
          className="fixed inset-x-0 z-40"
          inert={videoActive}
          style={{ bottom: "var(--prism-bottom-bar, 0px)", minHeight: MINI_BAR_HEIGHT }}
          data-testid="mini-player"
          data-expanded={expanded ? "true" : "false"}
        >
          {/*
            One progressive top edge blur matching the top bar; expanding shifts it upward smoothly. On
            phones it runs on under the tab bar (which draws none while the player shows), so the bar
            and the tabs are one blurred surface.
          */}
          <BarBlur
            edge="top"
            overhang={contentBelow || expanded}
            tint={onDetail ? "transparent" : undefined}
            extend="var(--prism-bottom-bar, 0px)"
          />
          <div ref={accentRef}>
            {expanded && <NowPlayingSheet engine={engine} coverUrl={coverUrl} />}
            <MiniBar engine={engine} coverUrl={coverUrl} />
          </div>
        </div>
      )}
    </>
  );
}
