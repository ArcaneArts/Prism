import { useState } from "react";
import { Badge, Button, List, ListRow } from "@prism/ui";
import { useCastConfig, useMetricsSettings, useProviderSettings, useRelaySettings } from "../../../lib/queries";
import { CastReceiverDialog } from "./CastReceiverDialog";
import { MetricsDialog } from "./MetricsDialog";
import { RelayDialog } from "./RelayDialog";
import { TmdbDialog } from "./TmdbDialog";

export function IntegrationsList() {
  const provider = useProviderSettings().data;
  const relay = useRelaySettings().data;
  const metrics = useMetricsSettings().data;
  const cast = useCastConfig().data;
  const [editing, setEditing] = useState<"tmdb" | "relay" | "metrics" | "cast" | null>(null);
  const close = () => setEditing(null);
  return (
    <>
      <List title="Integrations">
        <ListRow
          title="TMDB"
          detail="Movie and TV metadata"
          trailing={
            <>
              <Badge variant={provider?.tmdb_configured ? "success" : "warning"}>
                {provider?.tmdb_configured ? "Configured" : "Not set"}
              </Badge>
              <Button size="sm" variant="outline" onClick={() => setEditing("tmdb")} data-testid="admin-edit-tmdb">
                {provider?.tmdb_configured ? "Change key" : "Set key"}
              </Button>
            </>
          }
        />
        <ListRow
          title="Relay"
          detail={relay?.relay_url || "Remote access when direct connections fail"}
          trailing={
            <>
              <Badge variant={relay?.enabled ? "default" : "outline"}>{relay?.enabled ? "On" : "Off"}</Badge>
              <Button size="sm" variant="outline" onClick={() => setEditing("relay")} data-testid="admin-edit-relay">
                Configure
              </Button>
            </>
          }
        />
        <ListRow
          title="Prometheus metrics"
          detail="Requests, bytes served, jobs, transcodes and storage at /metrics"
          trailing={
            <>
              <Badge variant={metrics?.enabled ? "default" : "outline"} data-testid="metrics-state">
                {metrics?.enabled ? "On" : "Off"}
              </Badge>
              <Button size="sm" variant="outline" onClick={() => setEditing("metrics")} data-testid="admin-edit-metrics">
                Configure
              </Button>
            </>
          }
        />
        <ListRow
          title="Chromecast receiver"
          detail={
            cast?.receiver_app_id
              ? "Prism's receiver plays S3 media straight from the bucket and decrypts it on the TV"
              : "Google's Default Media Receiver, streaming through this server"
          }
          trailing={
            <>
              <Badge variant={cast?.receiver_app_id ? "default" : "outline"} data-testid="cast-receiver-state">
                {cast?.receiver_app_id ?? "Default"}
              </Badge>
              <Button size="sm" variant="outline" onClick={() => setEditing("cast")} data-testid="admin-edit-cast">
                Configure
              </Button>
            </>
          }
        />
      </List>
      {editing === "tmdb" && <TmdbDialog onClose={close} />}
      {editing === "metrics" && <MetricsDialog onClose={close} />}
      {editing === "relay" && <RelayDialog onClose={close} />}
      {editing === "cast" && <CastReceiverDialog onClose={close} />}
    </>
  );
}
