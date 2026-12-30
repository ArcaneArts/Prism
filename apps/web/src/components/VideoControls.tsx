import type { ComponentProps, ReactNode } from "react";
import { Pause, Play, RotateCcw, RotateCw, Settings2 } from "lucide-react";
import { cn } from "@prism/ui";
import { TrickplayScrubBar } from "./TrickplayPreview";
import { VideoCaptions } from "./VideoTrackPicker";
import { VideoDisplayControls, VideoSound, VideoPreferences } from "./VideoDisplayControls";
import { useVideoControls } from "./useVideoControls";

type VideoControlsProps = ComponentProps<typeof TrickplayScrubBar> & {
  header: ReactNode;
  actions: ReactNode;
  preferences: ReactNode;
};

function JumpButton({ forward, jump }: { forward: boolean; jump: (ms: number) => void }) {
  const Icon = forward ? RotateCw : RotateCcw;
  return (
    <button type="button" className="relative grid size-14 place-items-center rounded-full bg-black/50 hover:bg-black/70"
      onClick={() => jump(forward ? 10_000 : -10_000)}
      aria-label={forward ? "Forward 10 seconds" : "Back 10 seconds"}
      data-testid={forward ? "video-skip-forward" : "video-skip-back"}>
      <Icon className="size-8" strokeWidth={1.6} />
      <span aria-hidden className="absolute pt-0.5 text-[11px] font-bold">10</span>
    </button>
  );
}

export function VideoControls({ header, actions, preferences, ...timeline }: VideoControlsProps) {
  const { video } = timeline;
  const { root, activity, visible, settings, setSettings, settingsButton, paused, jump, toggle } = useVideoControls(video);

  return (
    <div ref={root} {...activity} role="group" aria-label="Video controls" tabIndex={-1}
      data-testid="video-controls" data-visible={visible}
      className={cn("absolute inset-0 touch-manipulation select-none text-white outline-none", !visible && "cursor-none")}>
      <div className={cn("absolute inset-0 motion-safe:transition-opacity motion-safe:duration-200",
        !visible && "pointer-events-none opacity-0")}>
        {header}
        <div className="prism-video-transport absolute inset-x-0 top-1/2 flex -translate-y-1/2 items-center justify-center gap-5 sm:gap-9">
          <JumpButton forward={false} jump={jump} />
          <button type="button" onClick={toggle} aria-label={paused ? "Play" : "Pause"} data-testid="video-play-toggle"
            className="grid size-[4.5rem] place-items-center rounded-full bg-white text-black shadow-lg transition-transform hover:scale-105 active:scale-95">
            {paused ? <Play className="ml-1 size-8 fill-current" /> : <Pause className="size-8 fill-current" />}
          </button>
          <JumpButton forward jump={jump} />
        </div>
        <div className="absolute inset-x-0 bottom-0 bg-linear-to-t from-black/90 via-black/50 to-transparent pt-9"
          style={{
            paddingLeft: "max(1rem, env(safe-area-inset-left))",
            paddingRight: "max(1rem, env(safe-area-inset-right))",
            paddingBottom: "max(0.375rem, env(safe-area-inset-bottom))",
          }}>
          <TrickplayScrubBar {...timeline} />
          <div className="prism-video-actions -mx-1.5 flex items-center justify-between text-white/90 sm:gap-1">
            {video && <VideoSound video={video} />}
            {actions}
            <div className="hidden flex-1 sm:block" />
            {video && <VideoCaptions video={video} />}
            <button ref={settingsButton} type="button" aria-label="Playback settings" aria-expanded={settings}
              data-testid="video-settings-btn" onClick={() => setSettings(!settings)}>
              <Settings2 />
            </button>
            {video && <VideoDisplayControls video={video} />}
          </div>
          <div hidden={!settings} data-settings="" role="group" aria-label="Playback settings"
            className="absolute right-[max(1rem,env(safe-area-inset-right))] bottom-[calc(3rem+env(safe-area-inset-bottom))] z-40 max-h-[calc(100dvh-7rem)] max-w-[calc(100%-2rem)] space-y-4 overflow-auto rounded-2xl border border-white/15 bg-zinc-950/95 p-4 text-sm shadow-2xl">
            {video && <VideoPreferences video={video} />}
            {preferences}
          </div>
        </div>
      </div>
    </div>
  );
}
