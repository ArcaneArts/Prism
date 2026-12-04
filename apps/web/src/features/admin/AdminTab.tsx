import { useState } from "react";
import { Cloud, Plus, UserPlus } from "lucide-react";
import { ActionButton, PageActions } from "@prism/ui";
import { useLibraries, useSources, useStorageConnections } from "../../lib/queries";
import { LibrariesList } from "./libraries/LibrariesList";
import { LibraryDialog } from "./libraries/LibraryDialog";
import { DesktopWorkerCard } from "./settings/DesktopWorkerCard";
import { FeatureSettings } from "./settings/FeatureSettings";
import { IntegrationsList } from "./settings/IntegrationsList";
import { ConnectionDialog } from "./storage/ConnectionDialog";
import { ConnectionsList } from "./storage/ConnectionsList";
import { SourceDialog } from "./storage/SourceDialog";
import { SourcesList } from "./storage/SourcesList";
import { UserDialog } from "./users/UserDialog";
import { UsersList } from "./users/UsersList";

type DialogKind = "source" | "connection" | "library" | "user" | null;

/** Admin: settings, storage, libraries and users. Header actions open the dialogs. */
export function AdminTab({ section, onSection }: { section: string; onSection: (section: string) => void }) {
  const [dialog, setDialog] = useState<DialogKind>(null);
  const close = () => setDialog(null);
  const conns = useStorageConnections().data;
  const sources = useSources().data;
  const libs = useLibraries().data;

  return (
    <div className="space-y-6" data-testid="admin-tab">
      {section === "settings" && (
        <>
          <DesktopWorkerCard />
          <IntegrationsList />
          <FeatureSettings />
        </>
      )}

      {section === "storage" && (
        <>
          <PageActions>
            <ActionButton icon={Cloud} label="Add S3" variant="outline" onClick={() => setDialog("connection")} data-testid="admin-add-connection" />
            <ActionButton icon={Plus} label="Add folder" onClick={() => setDialog("source")} data-testid="admin-add-source" />
          </PageActions>
          <SourcesList sources={sources} conns={conns} onAdd={() => setDialog("source")} />
          <ConnectionsList conns={conns} />
        </>
      )}

      {section === "libraries" && (
        <>
          <PageActions>
            <ActionButton icon={Plus} label="New library" onClick={() => setDialog("library")} data-testid="admin-add-library" />
          </PageActions>
          <LibrariesList libs={libs} sources={sources} onAdd={() => setDialog("library")} />
        </>
      )}

      {section === "users" && (
        <>
          <PageActions>
            <ActionButton icon={UserPlus} label="Add user" onClick={() => setDialog("user")} data-testid="admin-add-user" />
          </PageActions>
          <UsersList libs={libs} />
        </>
      )}

      {dialog === "source" && <SourceDialog conns={conns ?? []} onClose={close} onAddConnection={() => setDialog("connection")} />}
      {dialog === "connection" && <ConnectionDialog onClose={close} />}
      {dialog === "library" && (
        <LibraryDialog
          sources={sources ?? []}
          onClose={close}
          onAddSource={() => {
            onSection("storage");
            setDialog("source");
          }}
        />
      )}
      {dialog === "user" && <UserDialog onClose={close} />}
    </div>
  );
}
