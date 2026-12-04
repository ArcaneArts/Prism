import { useAudioStore } from "../../../lib/audioStore";
import { prismClient } from "../../../lib/store";
import { MiniBar } from "./MiniBar";
import { NowPlayingSheet } from "./NowPlayingSheet";
import { usePlayerEngine } from "./usePlayerEngine";

/**
 * The app-wide audio player: one `<audio>` element driven by {@link usePlayerEngine}, the mini bar,
 * and the now-playing sheet when expanded. Mounted once in App, outside the mode tabs.
 */
export function MiniPlayer() {
  const engine = usePlayerEngine();
  const expanded = useAudioStore((s) => s.expanded);
  const item = engine.currentItem;
  if (!item) return null;
  const coverUrl = item.posterArtifactId ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.posterArtifactId}`) : null;

  return (
    <>
      <audio ref={engine.audioRef} data-testid="prism-audio-element" {...engine.audioProps} />
      {expanded && <NowPlayingSheet engine={engine} coverUrl={coverUrl} />}
      <MiniBar engine={engine} coverUrl={coverUrl} />
    </>
  );
}
