import { useEffect, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { Crown, Pause, Play, Send, Users, Wifi, WifiOff } from "lucide-react";
import { mediaPositionMs } from "@prism/player";
import { Badge, Button, Input, Switch } from "@prism/ui";
import { prismClient } from "../lib/store";
import type { WatchPartyConnection } from "../lib/useWatchParty";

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
  connection: WatchPartyConnection;
  onClose: () => void;
  video: HTMLVideoElement | null;
  onExited: () => void;
}

type ExitAction = "leave" | "end";

async function exitParty({ roomId, action, scope }: { roomId: string; action: ExitAction; scope: AbortSignal }) {
  scope.throwIfAborted();
  const request = new AbortController();
  const abort = () => request.abort();
  const timeout = window.setTimeout(abort, 12_000);
  scope.addEventListener("abort", abort, { once: true });
  try {
    if (action === "end") await prismClient.closeWatchParty(roomId, request.signal);
    else await prismClient.leaveWatchParty(roomId, request.signal);
  } finally {
    window.clearTimeout(timeout);
    scope.removeEventListener("abort", abort);
  }
}

/** Watch Together sidebar: invite code, members, buffering barrier, shared controls, chat. */
export function WatchPartyPanel({ connection, onClose, onExited, video }: WatchPartyPanelProps) {
  const exit = useMutation({ mutationFn: exitParty, networkMode: "always", retry: false });
  const submit = (action: ExitAction) => {
    if (connection.kind !== "live" || exit.isPending) return;
    const scope = prismClient.profileSignal;
    exit.mutate({ action, roomId: connection.snapshot.room.id, scope }, {
      onSuccess: () => { if (!scope.aborted) onExited(); },
    });
  };
  const state = connection.kind === "live" ? connection.snapshot.state : null;
  const status = { connecting: "Connecting", reconnecting: "Reconnecting", closed: "Closed", live: "Live" }[connection.kind];
  return (
    <aside
      className="w-full md:w-80 max-h-[calc(100%-9rem)] md:max-h-none shrink-0 flex flex-col gap-3 border-t md:border-t-0 md:border-l border-zinc-800 bg-zinc-950/90 p-4 overflow-y-auto"
      data-testid="watch-party-panel"
      data-status={state?.status ?? connection.kind}
      data-version={state?.version}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-semibold text-sm">
          <Users className="h-4 w-4" /> Watch Together
        </div>
        <Badge variant={state ? "success" : "secondary"} data-testid="watch-party-connection">
          {state ? <Wifi className="h-3 w-3" /> : <WifiOff className="h-3 w-3" />}
          <span className="ml-1" role="status">{status}</span>
        </Badge>
      </div>
      {connection.kind === "live" ? (
        <>
          <LiveRoom {...connection} video={video} />
          {exit.isError && (
            <p role="alert" className="text-xs text-red-300">
              {exit.variables.action === "end" ? "Could not end the party. Try again." : "Could not leave the party. Try again."}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" size="sm" disabled={exit.isPending} onClick={() => submit("leave")} data-testid="wp-leave-btn">
              {exit.isPending && exit.variables.action === "leave" ? "Leaving…" : "Leave party"}
            </Button>
            {connection.snapshot.isHost && (
              <Button variant="destructive" size="sm" disabled={exit.isPending} onClick={() => submit("end")} data-testid="wp-end-btn">
                {exit.isPending && exit.variables.action === "end" ? "Ending…" : "End for everyone"}
              </Button>
            )}
          </div>
        </>
      ) : connection.kind === "closed" ? (
        <>
          <p role="status" className="text-sm" data-testid="wp-closed">{connection.reason}</p>
          <Button variant="outline" size="sm" onClick={onClose}>Close player</Button>
        </>
      ) : (
        <p className="text-sm text-muted-foreground">Playback will wait for the room.</p>
      )}
    </aside>
  );
}

type LiveRoomProps = Extract<WatchPartyConnection, { kind: "live" }> & Pick<WatchPartyPanelProps, "video">;

function LiveRoom({ snapshot, controller, video }: LiveRoomProps) {
  const [chatText, setChatText] = useState("");
  const [seekSecs, setSeekSecs] = useState("");
  const [positionMs, setPositionMs] = useState(0);

  useEffect(() => {
    const t = window.setInterval(() => setPositionMs(video ? mediaPositionMs(video) : 0), 250);
    return () => window.clearInterval(t);
  }, [video]);

  const { state, members, room, canControl, isHost } = snapshot;
  const waitingNames = members
    .filter((m) => state.waiting_for.includes(m.user_id))
    .map((m) => m.display_name);

  return (
    <>
      <div className="rounded-md border border-zinc-800 p-2 text-xs">
        <div className="text-muted-foreground">Invite code</div>
        <div className="select-text font-mono text-lg tracking-widest" data-testid="watch-party-invite-code">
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
        {snapshot.lastDriftMs != null && (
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

      {snapshot.autoplayBlocked && (
        <Button size="sm" onClick={() => controller.resumeAfterGesture()} data-testid="wp-resume-btn">
          Tap to join playback
        </Button>
      )}

      <div className="space-y-2">
        <div className="flex gap-2">
          <Button
            size="sm"
            disabled={!canControl}
            onClick={() => controller.requestPlay()}
            data-testid="wp-play-btn"
          >
            <Play className="h-4 w-4" /> Play
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={!canControl}
            onClick={() => controller.requestPause()}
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
            if (Number.isFinite(secs)) controller.requestSeek(secs * 1000);
          }}
        >
          <Input
            type="number"
            aria-label="Seek to seconds"
            required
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
          <Switch
              label="Everyone can control playback"
              className="text-xs"
              checked={state.control_mode === "open"}
              onChange={(event) => controller.setControlMode(event.target.checked ? "open" : "host_only")}
              data-testid="watch-party-open-controls"
            />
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
              onClick={() => controller.sendReaction(emoji)}
              data-testid={`wp-react-${emoji}`}
            >
              {emoji}
            </Button>
          ))}
        </div>
        <ul className="flex-1 space-y-1 overflow-y-auto text-xs" data-testid="wp-chat-log">
          {snapshot.chat.map((c) => (
            <li key={c.id} data-testid="wp-chat-message" data-kind={c.kind}>
              <span className="font-semibold">{c.display_name}:</span> {c.text}
            </li>
          ))}
        </ul>
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            controller.sendChat(chatText);
            setChatText("");
          }}
        >
          <Input
            aria-label="Party message"
            placeholder="Say something…"
            maxLength={500}
            value={chatText}
            onChange={(e) => setChatText(e.target.value)}
            data-testid="wp-chat-input"
          />
          <Button size="icon" type="submit" variant="outline" aria-label="Send message" data-testid="wp-chat-send">
            <Send className="h-4 w-4" />
          </Button>
        </form>
      </div>

      {snapshot.error && (
        <p role="alert" className="text-xs text-red-300" data-testid="wp-error">
          {snapshot.error.message}
        </p>
      )}
    </>
  );
}
