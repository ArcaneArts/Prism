import { useEffect, useState } from "react";
import { Crown, Pause, Play, Send, Users, Wifi, WifiOff } from "lucide-react";
import type { WatchPartyRoomDto } from "@prism/api-client";
import type { WatchPartySnapshot, WatchPartySyncController } from "@prism/player";
import { Badge, Button, Input } from "@prism/ui";

const REACTIONS = ["👍", "😂", "😮", "❤️"];

function fmt(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const mm = h > 0 ? String(m).padStart(2, "0") : String(m);
  return `${h > 0 ? `${h}:` : ""}${mm}:${String(s).padStart(2, "0")}`;
}

interface WatchPartyPanelProps {
  room: WatchPartyRoomDto;
  snapshot: WatchPartySnapshot | null;
  controller: WatchPartySyncController | null;
  connected: boolean;
  video: HTMLVideoElement | null;
  onLeave: () => void;
  onEnd: () => void;
}

/** Watch Together sidebar: invite code, members, buffering barrier, shared controls, chat. */
export function WatchPartyPanel({
  room,
  snapshot,
  controller,
  connected,
  video,
  onLeave,
  onEnd,
}: WatchPartyPanelProps) {
  const [chatText, setChatText] = useState("");
  const [seekSecs, setSeekSecs] = useState("");
  const [positionMs, setPositionMs] = useState(0);

  useEffect(() => {
    const t = window.setInterval(() => setPositionMs((video?.currentTime ?? 0) * 1000), 250);
    return () => window.clearInterval(t);
  }, [video]);

  const state = snapshot?.state ?? room.state;
  const members = snapshot?.members ?? room.members;
  const canControl = snapshot?.canControl ?? false;
  const isHost = snapshot?.isHost ?? false;
  const waitingNames = members
    .filter((m) => state.waiting_for.includes(m.user_id))
    .map((m) => m.display_name);

  return (
    <aside
      className="w-full md:w-80 shrink-0 flex flex-col gap-3 border-t md:border-t-0 md:border-l border-zinc-800 bg-zinc-950/90 p-4 overflow-y-auto"
      data-testid="watch-party-panel"
      data-status={state.status}
      data-version={state.version}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-semibold text-sm">
          <Users className="h-4 w-4" /> Watch Together
        </div>
        <Badge variant={connected ? "success" : "secondary"} data-testid="watch-party-connection">
          {connected ? <Wifi className="h-3 w-3" /> : <WifiOff className="h-3 w-3" />}
          <span className="ml-1">{connected ? "Live" : "Connecting"}</span>
        </Badge>
      </div>

      <div className="rounded-md border border-zinc-800 p-2 text-xs">
        <div className="text-muted-foreground">Invite code</div>
        <div className="font-mono text-lg tracking-widest" data-testid="watch-party-invite-code">
          {room.invite_code}
        </div>
      </div>

      <div className="flex items-center gap-2 text-xs">
        <Badge variant="outline" data-testid="watch-party-status">
          {state.status}
        </Badge>
        <span className="font-mono" data-testid="wp-position">
          {fmt(positionMs)}
        </span>
        {snapshot?.lastDriftMs != null && (
          <span className="text-muted-foreground" data-testid="wp-drift">
            drift {snapshot.lastDriftMs} ms
          </span>
        )}
      </div>

      {state.status === "buffering" && (
        <div
          className="rounded-md border border-amber-800 bg-amber-950/50 p-2 text-xs text-amber-200"
          data-testid="watch-party-waiting"
        >
          Waiting for everyone to buffer
          {waitingNames.length > 0 ? `: ${waitingNames.join(", ")}` : "…"}
        </div>
      )}

      {snapshot?.autoplayBlocked && (
        <Button size="sm" onClick={() => controller?.resumeAfterGesture()} data-testid="wp-resume-btn">
          Tap to join playback
        </Button>
      )}

      <div className="space-y-2">
        <div className="flex gap-2">
          <Button
            size="sm"
            disabled={!canControl}
            onClick={() => controller?.requestPlay()}
            data-testid="wp-play-btn"
          >
            <Play className="h-4 w-4" /> Play
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={!canControl}
            onClick={() => controller?.requestPause()}
            data-testid="wp-pause-btn"
          >
            <Pause className="h-4 w-4" /> Pause
          </Button>
        </div>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            const secs = Number(seekSecs);
            if (Number.isFinite(secs)) controller?.requestSeek(secs * 1000);
          }}
        >
          <Input
            type="number"
            min={0}
            step="0.1"
            placeholder="Seek to (s)"
            value={seekSecs}
            disabled={!canControl}
            onChange={(e) => setSeekSecs(e.target.value)}
            data-testid="wp-seek-input"
          />
          <Button size="sm" type="submit" variant="outline" disabled={!canControl} data-testid="wp-seek-btn">
            Seek
          </Button>
        </form>
        {!canControl && (
          <p className="text-xs text-muted-foreground" data-testid="wp-host-only-note">
            The host controls playback.
          </p>
        )}
        {isHost && (
          <label className="flex items-center gap-2 text-xs">
            <input
              type="checkbox"
              checked={state.control_mode === "open"}
              onChange={(e) => controller?.setControlMode(e.target.checked ? "open" : "host_only")}
              data-testid="watch-party-open-controls"
            />
            Everyone can control playback
          </label>
        )}
      </div>

      <div className="space-y-1">
        <div className="text-xs text-muted-foreground">Members</div>
        <ul className="space-y-1">
          {members.map((m) => (
            <li
              key={m.user_id}
              className="flex items-center justify-between gap-2 text-sm"
              data-testid={`watch-party-member-${m.display_name}`}
              data-connected={m.connected}
              data-ready={m.ready}
            >
              <span className="flex items-center gap-1 truncate">
                {m.role === "host" && <Crown className="h-3 w-3 text-amber-400" />}
                {m.display_name}
              </span>
              <span className="text-xs text-muted-foreground">
                {!m.connected
                  ? "offline"
                  : state.waiting_for.includes(m.user_id)
                    ? "buffering"
                    : m.drift_ms != null
                      ? `${m.drift_ms} ms`
                      : "ready"}
              </span>
            </li>
          ))}
        </ul>
      </div>

      <div className="flex-1 min-h-32 flex flex-col gap-2">
        <div className="flex gap-1">
          {REACTIONS.map((emoji) => (
            <Button
              key={emoji}
              size="sm"
              variant="ghost"
              onClick={() => controller?.sendReaction(emoji)}
              data-testid={`wp-react-${emoji}`}
            >
              {emoji}
            </Button>
          ))}
        </div>
        <ul className="flex-1 space-y-1 overflow-y-auto text-xs" data-testid="wp-chat-log">
          {(snapshot?.chat ?? []).map((c) => (
            <li key={c.id} data-testid="wp-chat-message" data-kind={c.kind}>
              <span className="font-semibold">{c.display_name}:</span> {c.text}
            </li>
          ))}
        </ul>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            controller?.sendChat(chatText);
            setChatText("");
          }}
        >
          <Input
            placeholder="Say something…"
            maxLength={500}
            value={chatText}
            onChange={(e) => setChatText(e.target.value)}
            data-testid="wp-chat-input"
          />
          <Button size="icon" type="submit" variant="outline" data-testid="wp-chat-send">
            <Send className="h-4 w-4" />
          </Button>
        </form>
      </div>

      {snapshot?.error && (
        <p className="text-xs text-red-300" data-testid="wp-error">
          {snapshot.error.message}
        </p>
      )}
      {snapshot?.closed && (
        <p className="text-xs text-amber-200" data-testid="wp-closed">
          Watch party ended ({snapshot.closed})
        </p>
      )}

      <div className="flex gap-2">
        <Button variant="outline" size="sm" onClick={onLeave} data-testid="wp-leave-btn">
          Leave party
        </Button>
        {isHost && (
          <Button variant="destructive" size="sm" onClick={onEnd} data-testid="wp-end-btn">
            End for everyone
          </Button>
        )}
      </div>
    </aside>
  );
}
