import type { CSSProperties } from "react";
import { BarBlur, useArtworkAccent, useContentBelow, useEscape } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { useDetailStore } from "../../../lib/detailStore";
import { prismClient } from "../../../lib/store";
import { MiniBar, MINI_BAR_HEIGHT } from "./MiniBar";
import { NowPlayingSheet } from "./NowPlayingSheet";
import { usePlayerEngine } from "./usePlayerEngine";

/**
 * The app-wide audio player: one `<audio>` element driven by {@link usePlayerEngine} inside a
 * single persistent bottom bar sharing the top bar's neutral {@link BarBlur} glass. Expanding
 * grows the bar upward, shifting the top edge blur up to show larger artwork and details, while
 * the scrub bar, play button, and active states follow the artwork's accent color (or Music green).
 */
export function MiniPlayer() {
  const engine = usePlayerEngine();
  const expanded = useAudioStore((s) => s.expanded);
  const setExpanded = useAudioStore((s) => s.setExpanded);
  const contentBelow = useContentBelow();
  // Over a detail page the window is already the artwork's color: the bar (and the expanded
  // player) only blurs.
  const onDetail = useDetailStore((s) => s.stack.length > 0);
  const item = engine.currentItem;
  const coverUrl = item?.posterArtifactId
    ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.posterArtifactId}`)
    : null;
  const accent = useArtworkAccent(coverUrl) ?? { color: "#1ed760", on: "#04140b" };

  useEscape(expanded, () => setExpanded(false));

  if (!item) return null;

  const accentVars = {
    "--accent": accent.color,
    "--accent-on": accent.on,
  } as CSSProperties;

  return (
    <>
      <audio ref={engine.audioRef} data-testid="prism-audio-element" {...engine.audioProps} />
      <div
        className="fixed inset-x-0 z-40"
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
        <div
          className="transition-[--accent,--accent-on] duration-500 ease-out"
          style={accentVars}
        >
          {expanded && <NowPlayingSheet engine={engine} coverUrl={coverUrl} />}
          <MiniBar engine={engine} coverUrl={coverUrl} />
        </div>
      </div>
    </>
  );
}
