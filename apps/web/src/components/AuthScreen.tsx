import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Input } from "@prism/ui";
import { prismClient, useAuthStore } from "../lib/store";

export function AuthScreen() {
  const { serverUrl, setServerUrl, setAuth } = useAuthStore();
  const [urlInput, setUrlInput] = useState(serverUrl);
  const [username, setUsername] = useState("admin");
  const [displayName, setDisplayName] = useState("Admin");
  const [password, setPassword] = useState("");
  const [workerName, setWorkerName] = useState("Home Prism");
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const infoQuery = useQuery({
    queryKey: ["server-info", serverUrl],
    queryFn: () => prismClient.getInfo(),
    retry: false,
  });

  const isBootstrap = infoQuery.data ? !infoQuery.data.initialized : false;

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      if (isBootstrap) {
        const res = await prismClient.bootstrap({
          setup_token: null,
          username,
          display_name: displayName,
          password,
          worker_display_name: workerName,
        });
        setAuth(res, infoQuery.data?.worker_id);
      } else {
        const res = await prismClient.login({
          username,
          password,
          device_id: "web-browser",
          device_name: navigator.userAgent.slice(0, 40),
          platform: "web",
        });
        setAuth(res, infoQuery.data?.worker_id);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "Authentication failed");
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="min-h-screen flex items-center justify-center bg-gradient-to-br from-zinc-950 via-zinc-900 to-violet-950/30 p-4">
      <Card className="w-full max-w-md border-zinc-800 bg-zinc-950/90 backdrop-blur">
        <CardHeader>
          <div className="flex items-center justify-between">
            <CardTitle className="text-2xl font-bold bg-gradient-to-r from-violet-400 to-cyan-400 bg-clip-text text-transparent">
              PRISM
            </CardTitle>
            {infoQuery.data && (
              <Badge variant={isBootstrap ? "warning" : "success"}>
                {isBootstrap ? "First-Run Setup" : infoQuery.data.display_name}
              </Badge>
            )}
          </div>
          <p className="text-xs text-muted-foreground">
            {isBootstrap
              ? "Create the owner administrator account for this Prism Worker."
              : "Sign in to your Prism Worker."}
          </p>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-muted-foreground">Worker URL</label>
            <div className="flex gap-2">
              <Input
                value={urlInput}
                onChange={(e) => setUrlInput(e.target.value)}
                placeholder="http://127.0.0.1:8420"
                data-testid="worker-url-input"
              />
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => setServerUrl(urlInput)}
              >
                Connect
              </Button>
            </div>
            {infoQuery.isError && (
              <p className="text-xs text-red-400">
                Could not reach worker at {serverUrl}
              </p>
            )}
          </div>

          <form onSubmit={handleSubmit} className="space-y-3">
            {isBootstrap && (
              <div className="space-y-1">
                <label className="text-xs font-medium text-muted-foreground">
                  Worker Name
                </label>
                <Input
                  value={workerName}
                  onChange={(e) => setWorkerName(e.target.value)}
                  required
                />
              </div>
            )}
            <div className="space-y-1">
              <label className="text-xs font-medium text-muted-foreground">Username</label>
              <Input
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                required
                data-testid="auth-username"
              />
            </div>
            {isBootstrap && (
              <div className="space-y-1">
                <label className="text-xs font-medium text-muted-foreground">
                  Display Name
                </label>
                <Input
                  value={displayName}
                  onChange={(e) => setDisplayName(e.target.value)}
                  required
                  data-testid="auth-display-name"
                />
              </div>
            )}
            <div className="space-y-1">
              <label className="text-xs font-medium text-muted-foreground">Password</label>
              <Input
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
                minLength={6}
                data-testid="auth-password"
              />
            </div>

            {error && (
              <div className="rounded-md bg-red-950/50 border border-red-900 p-2.5 text-xs text-red-300">
                {error}
              </div>
            )}

            <Button
              type="submit"
              className="w-full"
              disabled={submitting || infoQuery.isError}
              data-testid="auth-submit"
            >
              {submitting
                ? "Please wait..."
                : isBootstrap
                  ? "Initialize Worker & Sign In"
                  : "Sign In"}
            </Button>
          </form>
        </CardContent>
      </Card>
    </div>
  );
}
