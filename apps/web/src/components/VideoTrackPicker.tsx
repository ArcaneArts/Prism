import { useEffect, useState, type SelectHTMLAttributes } from "react";
import { Captions, type LucideIcon } from "lucide-react";
import { cn } from "@prism/ui";

/** Keep the platform picker and keyboard support behind a compact, labelled icon. */
export function VideoTrackPicker({ icon: Icon, active, ...props }: SelectHTMLAttributes<HTMLSelectElement> & {
  icon: LucideIcon;
  active?: boolean;
}) {
  return (
    <label title={props.title || props["aria-label"]}
      className={cn("relative grid size-11 shrink-0 place-items-center rounded-full hover:bg-white/15 focus-within:ring-2",
        active && "bg-white/20")}>
      <Icon aria-hidden className="size-5" />
      <select {...props} className="absolute inset-0 size-full cursor-pointer opacity-0" />
    </label>
  );
}

export function VideoCaptions({ video }: { video: HTMLVideoElement }) {
  const [tracks, setTracks] = useState<TextTrack[]>([]);
  useEffect(() => {
    const list = video.textTracks;
    const sync = () => setTracks(Array.from(list).filter(t => t.kind === "subtitles" || t.kind === "captions"));
    sync();
    const events = ["addtrack", "removetrack", "change"];
    for (const event of events) list.addEventListener(event, sync);
    return () => {
      for (const event of events) list.removeEventListener(event, sync);
    };
  }, [video]);

  if (!tracks.length) return null;
  const selected = tracks.findIndex(track => track.mode === "showing");
  return (
    <VideoTrackPicker icon={Captions} aria-label="Captions" data-testid="video-captions"
      active={selected >= 0} value={selected}
      onChange={event => {
        const next = tracks[Number(event.target.value)];
        for (const track of tracks) track.mode = track === next ? "showing" : "disabled";
      }}>
      <option value={-1}>Off</option>
      {tracks.map((track, index) => (
        <option key={index} value={index}>{track.label || track.language || `Track ${index + 1}`}</option>
      ))}
    </VideoTrackPicker>
  );
}
