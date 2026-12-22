import { Globe, Monitor, MonitorSmartphone, Pause, Play, SkipBack, SkipForward, Smartphone, Tv } from "lucide-react";
import { PrismApiError, type ActivePlayerDto, type PlayerAction, type PlayerControls, type PlayerSnapshot } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Badge, Button, Dialog, EmptyState, IconButton, List, ListRow, Scrubber, Skeleton } from "@prism/ui";
import { progressOwner } from "../../lib/progressSync";
import { useActivePlayers, useControlPlayer } from "../../lib/queries";

const status = { playing: "Playing", paused: "Paused", buffering: "Buffering" } satisfies Record<PlayerSnapshot["state"], string>;

function deviceName(player: ActivePlayerDto) {
  const label = player.device_name.trim();
  if (label === "Bootstrap Client") return "Setup device";
  if (label.startsWith("Mozilla/")) return "Web browser";
  return label || "Unnamed device";
}

function feedback(status: PlayerControls["status"], error: unknown) {
  if (status === "pending") return "Waiting for device…";
  if (error instanceof PrismApiError && [403, 404, 409].includes(error.status)) {
    return "Player changed. Check what's playing and try again.";
  }
  if (error) return "Couldn't reach the worker. Check playback before trying again.";
  if (status === "expired") return "Device didn't respond. Check playback before trying again.";
  if (status === "rejected") return "Device couldn't apply that change. Try again.";
  return null;
}

function RemoteControls({ owner, player, controls }: { owner: string; player: ActivePlayerDto; controls: PlayerControls }) {
  const command = useControlPlayer(owner, player.player_id);
  const { revision, observed_at_ms, transport, status } = controls;
  const paused = player.playback.state === "paused";
  const busy = command.isPending || status === "pending";
  const send = (action: PlayerAction) => {
    if (!busy && owner === progressOwner()) command.mutate({ revision, observed_at_ms, action });
  };
  const message = feedback(busy ? "pending" : status, command.variables?.revision === revision ? command.error : null);
  return (
    <div className="px-3 pb-2" role="group" aria-label={`Control ${player.title}`}>
      <div className="flex items-center gap-1">
        {transport.kind === "queue" && (
          <IconButton icon={SkipBack} label="Previous" disabled={!transport.previous} aria-disabled={busy || !transport.previous}
            onClick={() => send({ kind: "previous" })} />
        )}
        <IconButton icon={paused ? Play : Pause} label={paused ? "Play" : "Pause"} aria-disabled={busy}
          className="rounded-full bg-tint-950 text-tint-200" onClick={() => send({ kind: paused ? "play" : "pause" })} />
        {transport.kind === "queue" && (
          <IconButton icon={SkipForward} label="Next" disabled={!transport.next} aria-disabled={busy || !transport.next}
            onClick={() => send({ kind: "next" })} />
        )}
        {player.duration_ms != null && player.duration_ms > 0 && (
          <Scrubber className="ml-2 min-w-0 flex-1" label={`Seek in ${player.title}`} disabled={busy}
            positionMs={player.playback.position_ms} durationMs={player.duration_ms}
            onSeek={(position) => send({ kind: "seek", position_ms: Math.round(position) })} />
        )}
      </div>
      {message && <p role="status" className="mt-1 text-xs text-muted-foreground">{message}</p>}
    </div>
  );
}

function PlayerRow({ owner, player, duplicate }: { owner: string; player: ActivePlayerDto; duplicate: boolean }) {
  const { platform, playback, duration_ms } = player;
  const icon = platform === "desktop" ? Monitor : platform === "tv" ? Tv
    : platform === "ios" || platform === "android" ? Smartphone : Globe;
  return (
    <div data-testid="active-player">
      <ListRow
        icon={icon}
        title={
          <>
            <span className="[overflow-wrap:anywhere]">
              {deviceName(player)}{duplicate && ` · ${player.player_id.slice(-4).toUpperCase()}`}
            </span>
            {player.current && <Badge variant="secondary">This device</Badge>}
          </>
        }
        detail={
          <span className="block whitespace-normal [overflow-wrap:anywhere]">
            <span className="block text-foreground">{player.title}</span>
            <span className="tabular-nums">
              {status[playback.state]} · {formatDurationMs(playback.position_ms)}
              {duration_ms != null && duration_ms > 0 && ` / ${formatDurationMs(duration_ms)}`}
            </span>
          </span>
        }
      />
      {player.controls && <RemoteControls owner={owner} player={player} controls={player.controls} />}
    </div>
  );
}

export function PlayersDialog({ owner, onClose }: { owner: string; onClose: () => void }) {
  const players = useActivePlayers(owner);
  const names = new Map<string, number>();
  for (const player of players.data ?? []) {
    const name = deviceName(player);
    names.set(name, (names.get(name) ?? 0) + 1);
  }
  return (
    <Dialog open onClose={onClose} title="Playing on devices" data-testid="players-dialog">
      {players.isError ? (
        <div className="space-y-3">
          <p role="alert" className="text-sm">Couldn't load active players. Check your connection to the worker.</p>
          <Button onClick={() => void players.refetch()} disabled={players.isFetching}>
            {players.isFetching ? "Retrying…" : "Try again"}
          </Button>
        </div>
      ) : players.isPending ? (
        <div role="status" aria-label="Loading players"><Skeleton className="h-16" /></div>
      ) : players.data.length === 0 ? (
        <EmptyState icon={MonitorSmartphone} title="Nothing playing" className="py-6">
          Play music or video on any device using this profile to see it here.
        </EmptyState>
      ) : (
        <List>
          {players.data.map((player) => (
            <PlayerRow key={player.player_id} owner={owner} player={player} duplicate={(names.get(deviceName(player)) ?? 0) > 1} />
          ))}
        </List>
      )}
    </Dialog>
  );
}
