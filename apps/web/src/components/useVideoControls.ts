import { useCallback, useEffect, useRef, useState } from "react";
import { mediaDurationMs, mediaPositionMs, seekMediaMs } from "@prism/player";
import { toast } from "@prism/ui";

const HIDE_DELAY = 3000;

export function useVideoControls(video: HTMLVideoElement | null) {
  const [paused, setPaused] = useState(true);
  const [visible, setVisible] = useState(true);
  const [settings, setSettings] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const keyboard = useRef(false);
  const pressing = useRef(false);
  const timer = useRef<number>(undefined);
  useEffect(() => {
    // Move keyboard input off the Play button that opened the sheet.
    const opener = document.activeElement;
    const dialog = root.current?.closest('[role="dialog"]');
    root.current?.focus({ preventScroll: true });
    return () => {
      if (!dialog?.isConnected && document.activeElement === document.body && opener instanceof HTMLElement) {
        opener.focus({ preventScroll: true });
      }
    };
  }, []);

  const reveal = useCallback(() => {
    window.clearTimeout(timer.current);
    setVisible(true);
    if (!video || video.paused || video.ended || settings || pressing.current) return;
    timer.current = window.setTimeout(() => {
      const focus = document.activeElement;
      if (keyboard.current && focus !== root.current && root.current?.contains(focus)) return;
      setVisible(false);
    }, HIDE_DELAY);
  }, [video, settings]);

  useEffect(() => {
    if (!video) return;
    const sync = () => {
      setPaused(video.paused || video.ended);
      reveal();
    };
    sync();
    const events = ["play", "pause", "ended", "emptied"];
    for (const event of events) video.addEventListener(event, sync);
    // Release outside the stage also ends interaction with a held button.
    const release = () => {
      if (!pressing.current) return;
      pressing.current = false;
      reveal();
    };
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", release);
    window.addEventListener("blur", release);
    return () => {
      window.clearTimeout(timer.current);
      for (const event of events) video.removeEventListener(event, sync);
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", release);
      window.removeEventListener("blur", release);
    };
  }, [video, reveal]);

  const toggle = useCallback(() => {
    if (!video) return;
    if (!video.paused && !video.ended) video.pause();
    else void video.play().catch(error => {
      if (error.name !== "AbortError") toast("Could not start playback.", "error");
    });
  }, [video]);
  const jump = useCallback((delta: number) => {
    if (!video?.readyState) return;
    seekMediaMs(video, Math.min(mediaDurationMs(video) ?? Infinity, mediaPositionMs(video) + delta));
  }, [video]);

  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey) return;
      keyboard.current = true;
      if (settings && event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setSettings(false);
        settingsButton.current?.focus();
        return;
      }
      const target = event.target instanceof HTMLElement ? event.target : null;
      if (event.key === "Tab" || root.current?.contains(target)) reveal();
      if (settings || target?.closest("input, select, textarea, [contenteditable]")) return;
      if (event.key === " " && target?.closest("button")) return;
      // Let the scrubber own its arrows, Home, End and page keys.
      if (event.key.startsWith("Arrow") && target?.closest('[role="slider"]')) return;
      switch (event.key.toLowerCase()) {
        case " ":
        case "k": toggle(); break;
        case "arrowleft": jump(event.shiftKey ? -30_000 : -5_000); break;
        case "arrowright": jump(event.shiftKey ? 30_000 : 5_000); break;
        default: return;
      }
      event.preventDefault();
      reveal();
    };
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  }, [settings, reveal, toggle, jump]);

  return {
    root, settingsButton, settings, setSettings, visible: visible || paused || settings, paused, toggle, jump,
    activity: {
      onPointerDownCapture: () => {
        keyboard.current = false;
        // Touch synthesizes a click after pointerup. Keep hidden targets out of hit testing until then.
        if (!visible) return;
        pressing.current = true;
        reveal();
      },
      onClick: (event: React.MouseEvent) => {
        if ((event.target as Element).closest("button, select, input, label, [role=slider], [data-settings]")) return;
        if (settings) setSettings(false);
        else if (!paused && visible) setVisible(false);
        else reveal();
      },
      onPointerMove: (event: React.PointerEvent) => {
        if (event.pointerType !== "touch" || visible) reveal();
      },
      onFocusCapture: (event: React.FocusEvent) => {
        // A blank tap can focus the stage between mousedown and its compatibility click.
        if (event.target !== root.current) reveal();
      },
      onBlurCapture: () => { if (visible) reveal(); },
    },
  };
}
