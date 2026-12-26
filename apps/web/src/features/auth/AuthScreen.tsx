import { useState } from "react";
import { Server } from "lucide-react";
import { Card, List, ListRow, errorText } from "@prism/ui";
import { AmbientWaves } from "../../effects";
import { serverLabel } from "../../lib/format";
import { useMediaQuery } from "../../lib/navigation";
import { useServerInfo } from "../../lib/queries";
import { useAuthStore } from "../../lib/store";
import { AuthForm } from "./AuthForm";
import { ServerField } from "./ServerField";

/**
 * Sign-in and first-run setup over a slow accent-tinted silk background. `AmbientWaves` loads its
 * WebGL chunk lazily and shows a static glow under reduced motion or without WebGL.
 */
export function AuthScreen() {
  const { serverUrl, setServerUrl, others, offerOthers, switchServer } = useAuthStore();
  const [error, setError] = useState<string | null>(null);
  const info = useServerInfo(serverUrl);
  const firstRun = info.data ? !info.data.initialized : false;
  // The shader squeezes its field by the aspect ratio; on a tall screen turn it 90° so light reaches the top and bottom.
  const narrow = useMediaQuery("(max-width: 640px)");

  return (
    <div
      className="relative flex min-h-dvh items-center justify-center overflow-hidden bg-background px-4 pb-[max(1rem,env(safe-area-inset-bottom))] pt-[max(1rem,var(--app-inset-top))]"
      data-testid="auth-screen"
    >
      <AmbientWaves opacity={0.55} speed={0.3} scale={narrow ? 3.2 : 2.2} rotation={narrow ? 90 : 0} />
      <Card className="relative w-full max-w-sm space-y-6 border-wash/[0.06] bg-card/75 p-6 shadow-2xl backdrop-blur-xl">
        <div className="space-y-1">
          <h1 className="text-2xl font-semibold tracking-tight">{firstRun ? "Set up Prism" : "Sign in"}</h1>
          {info.data && <p className="text-sm text-muted-foreground">{firstRun ? "Create the owner account" : info.data.display_name}</p>}
        </div>
        <ServerField key={serverUrl} serverUrl={serverUrl} unreachable={info.isError} onConnect={setServerUrl} />
        <AuthForm info={info.data} disabled={!info.data} />
        {offerOthers && others.length > 0 && (
          <List title="Already signed in">
            {others.map((login) => (
              <ListRow
                key={`${login.serverUrl} ${login.user.id}`}
                icon={Server}
                title={serverLabel(login)}
                detail={login.user.display_name}
                onClick={() => void switchServer(login).catch((failure) => setError(errorText(failure)))}
                data-testid="other-server"
              />
            ))}
          </List>
        )}
        {error && <p role="alert" className="text-sm text-red-400">{error}</p>}
      </Card>
    </div>
  );
}
