import { useState } from "react";
import { Badge, Button, List, ListRow } from "@prism/ui";
import { useProviderSettings, useRelaySettings } from "../../../lib/queries";
import { RelayDialog } from "./RelayDialog";
import { TmdbDialog } from "./TmdbDialog";

export function IntegrationsList() {
  const provider = useProviderSettings().data;
  const relay = useRelaySettings().data;
  const [editing, setEditing] = useState<"tmdb" | "relay" | null>(null);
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
      </List>
      {editing === "tmdb" && <TmdbDialog onClose={close} />}
      {editing === "relay" && <RelayDialog onClose={close} />}
    </>
  );
}
