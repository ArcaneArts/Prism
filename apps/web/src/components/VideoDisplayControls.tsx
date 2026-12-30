import { useEffect, useState } from "react";
import { Maximize, Minimize, PictureInPicture2, Volume2, VolumeX } from "lucide-react";
import { toast } from "@prism/ui";

type WebKitVideo = HTMLVideoElement & {
  webkitPresentationMode?: string;
  webkitSupportsPresentationMode?: (mode: string) => boolean;
  webkitSetPresentationMode?: (mode: string) => void;
};

function useVolume(video: HTMLVideoElement) {
  const [volume, setVolume] = useState(video.muted ? 0 : video.volume);
  useEffect(() => {
    const sync = () => setVolume(video.muted ? 0 : video.volume);
    sync();
    video.addEventListener("volumechange", sync);
    return () => video.removeEventListener("volumechange", sync);
  }, [video]);
  return volume;
}

export function VideoSound({ video }: { video: HTMLVideoElement }) {
  const volume = useVolume(video);
  return (
    <button type="button" aria-label={volume ? "Mute" : "Unmute"} onClick={() => {
      if (!video.volume) video.volume = 1;
      video.muted = Boolean(volume);
    }}>
      {volume ? <Volume2 /> : <VolumeX />}
    </button>
  );
}

// On iPhone only the hardware buttons can change output volume. Never probe the playing element.
function canSetVolume() {
  const probe = document.createElement("video");
  try {
    probe.volume = 0.5;
    return probe.volume === 0.5;
  } catch {
    return false;
  }
}

export function VideoPreferences({ video }: { video: HTMLVideoElement }) {
  const [adjustable] = useState(canSetVolume);
  const volume = useVolume(video);
  const [rate, setRate] = useState(video.playbackRate);
  useEffect(() => {
    const sync = () => setRate(video.playbackRate);
    video.addEventListener("ratechange", sync);
    return () => video.removeEventListener("ratechange", sync);
  }, [video]);
  return (
    <>
      {adjustable && (
        <label className="flex items-center justify-between gap-4">
          Volume
          <input type="range" min="0" max="1" step="0.05" value={volume} className="h-9 w-36 accent-white"
            onChange={event => {
              video.volume = Number(event.target.value);
              video.muted = video.volume === 0;
            }} />
        </label>
      )}
      <label className="flex items-center justify-between gap-4">
        Playback speed
        <select className="h-9 rounded-lg bg-white/10 px-3" value={rate}
          onChange={event => { video.playbackRate = Number(event.target.value); }}>
          {[0.5, 0.75, 1, 1.25, 1.5, 2].map(value => <option key={value} value={value}>{value}×</option>)}
        </select>
      </label>
    </>
  );
}

/** Fullscreen the sheet so the controls and captions remain with the picture. */
export function VideoDisplayControls({ video }: { video: WebKitVideo }) {
  const [fullscreen, setFullscreen] = useState(false);
  const [pip, setPip] = useState(false);
  const [webkitPip, setWebkitPip] = useState(false);
  useEffect(() => {
    const sync = () => {
      setFullscreen(Boolean(document.fullscreenElement));
      setPip(document.pictureInPictureElement === video || video.webkitPresentationMode === "picture-in-picture");
      setWebkitPip(Boolean(video.webkitSupportsPresentationMode?.("picture-in-picture") && video.webkitSetPresentationMode));
    };
    sync();
    document.addEventListener("fullscreenchange", sync);
    const events = ["loadedmetadata", "enterpictureinpicture", "leavepictureinpicture", "webkitpresentationmodechanged"];
    for (const event of events) video.addEventListener(event, sync);
    return () => {
      document.removeEventListener("fullscreenchange", sync);
      for (const event of events) video.removeEventListener(event, sync);
    };
  }, [video]);

  const standardPip = document.pictureInPictureEnabled && !video.disablePictureInPicture;
  const togglePip = async () => {
    try {
      if (document.pictureInPictureElement === video) await document.exitPictureInPicture();
      else if (standardPip) await video.requestPictureInPicture();
      else video.webkitSetPresentationMode?.(pip ? "inline" : "picture-in-picture");
    } catch {
      toast("Picture in picture is unavailable for this video.", "error");
    }
  };
  const toggleFullscreen = async () => {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await video.closest('[role="dialog"]')?.requestFullscreen();
    } catch {
      toast("Fullscreen is unavailable.", "error");
    }
  };
  return (
    <>
      {(standardPip || webkitPip) && (
        <button type="button" aria-label={pip ? "Exit picture in picture" : "Picture in picture"} onClick={togglePip}>
          <PictureInPicture2 />
        </button>
      )}
      {document.fullscreenEnabled && (
        <button type="button" aria-label={fullscreen ? "Exit fullscreen" : "Fullscreen"} onClick={toggleFullscreen}>
          {fullscreen ? <Minimize /> : <Maximize />}
        </button>
      )}
    </>
  );
}
