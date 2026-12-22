import { Globe, Monitor, MonitorSmartphone, Smartphone, Tv } from "lucide-react";
import type { ActivePlayerDto, PlayerSnapshot } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Badge, Button, Dialog, EmptyState, List, ListRow, Skeleton } from "@prism/ui";
import { useActivePlayers } from "../../lib/queries";

const status = { playing: "Playing", paused: "Paused", buffering: "Buffering" } satisfies Record<PlayerSnapshot["state"], string>;

function deviceName(player: ActivePlayerDto) {
  const label = player.device_name.trim();
  if (label === "Bootstrap Client") return "Setup device";
  if (label.startsWith("Mozilla/")) return "Web browser";
  return label || "Unnamed device";
}

function PlayerRow({ player, duplicate }: { player: ActivePlayerDto; duplicate: boolean }) {
  const { platform, playback, duration_ms } = player;
  const icon = platform === "desktop" ? Monitor : platform === "tv" ? Tv
    : platform === "ios" || platform === "android" ? Smartphone : Globe;
  return (
    <ListRow
      data-testid="active-player"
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
            <PlayerRow key={player.player_id} player={player} duplicate={(names.get(deviceName(player)) ?? 0) > 1} />
          ))}
        </List>
      )}
    </Dialog>
  );
}
