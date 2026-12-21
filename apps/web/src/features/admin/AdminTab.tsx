import { useState } from "react";
import { Plus, UserPlus } from "lucide-react";
import { ActionButton, PageActions } from "@prism/ui";
import { useLibraries } from "../../lib/queries";
import { DashboardView } from "./dashboard/DashboardView";
import { LibrariesGrid } from "./libraries/LibrariesGrid";
import { LibraryDialog } from "./libraries/LibraryDialog";
import { DesktopWorkerCard } from "./settings/DesktopWorkerCard";
import { FeatureSettings } from "./settings/FeatureSettings";
import { IntegrationsList } from "./settings/IntegrationsList";
import { TranscodeSettings } from "./settings/TranscodeSettings";
import { UserDialog } from "./users/UserDialog";
import { UsersList } from "./users/UsersList";

type DialogKind = "library" | "user" | null;

/**
 * Admin: the dashboard, server settings, libraries (each library's page manages its storage) and
 * users.
 * Header actions open the dialogs.
 */
export function AdminTab({ section }: { section: string }) {
  const [dialog, setDialog] = useState<DialogKind>(null);
  const close = () => setDialog(null);
  const libs = useLibraries().data;

  return (
    <div className="space-y-6" data-testid="admin-tab">
      {section === "dashboard" && <DashboardView />}
      {section === "settings" && (
        <>
          <DesktopWorkerCard />
          <IntegrationsList />
          <TranscodeSettings />
          <FeatureSettings />
        </>
      )}

      {section === "libraries" && (
        <>
          <PageActions>
            <ActionButton icon={Plus} label="New library" onClick={() => setDialog("library")} data-testid="admin-add-library" />
          </PageActions>
          <LibrariesGrid libs={libs} onAdd={() => setDialog("library")} />
        </>
      )}

      {section === "users" && (
        <>
          <PageActions>
            <ActionButton icon={UserPlus} label="Add user" onClick={() => setDialog("user")} data-testid="admin-add-user" />
          </PageActions>
          <UsersList />
        </>
      )}

      {dialog === "library" && <LibraryDialog onClose={close} />}
      {dialog === "user" && <UserDialog onClose={close} />}
    </div>
  );
}
