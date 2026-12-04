import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderOpen, MonitorCog, RefreshCw, RotateCw } from "lucide-react";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle } from "@prism/ui";
import { desktopWorkerApi, type DesktopStatus } from "../lib/desktopBridge";

function jobsText(s: DesktopStatus): string {
  const j = s.jobs;
  if (!j) return "unavailable";
  const parts = [
    j.running ? `${j.running} running` : null,
    j.queued ? `${j.queued} queued` : null,
    j.cloud_waiting ? `${j.cloud_waiting} waiting for cloud download` : null,
    j.failed_last_hour ? `${j.failed_last_hour} failed in the last hour` : null,
  ].filter(Boolean);
  return parts.length ? parts.join(" · ") : "idle";
}

/** Desktop app only: the worker running inside this app (the same controls as the tray menu). */
export function DesktopWorkerCard() {
  const api = desktopWorkerApi();
  const qc = useQueryClient();
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const q = useQuery({
    queryKey: ["desktop-status"],
    queryFn: () => api!.status(),
    enabled: api !== null,
    refetchInterval: 2000,
  });
  if (!api) return null;
  const s = q.data;

  const act = async (label: string, fn: () => Promise<unknown>) => {
    setBusy(true);
    setMessage(null);
    try {
      const r = await fn();
      setMessage(typeof r === "number" ? `${label}: ${r}` : label);
    } catch (err) {
      setMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
      await qc.invalidateQueries({ queryKey: ["desktop-status"] });
    }
  };

  return (
    <Card data-testid="desktop-worker-card">
      <CardHeader>
        <CardTitle className="text-sm flex items-center gap-2">
          <MonitorCog className="h-4 w-4" /> This computer's worker
          {s && (
            <Badge variant={s.worker_running ? "success" : "outline"}>{s.worker_running ? "running" : "stopped"}</Badge>
          )}
          {message && <span className="text-xs font-normal text-muted-foreground">{message}</span>}
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-3 text-sm">
        {!s ? (
          <p className="text-xs text-muted-foreground">Loading…</p>
        ) : (
          <>
            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-xs">
              <dt className="text-muted-foreground">Address</dt>
              <dd className="font-mono">{s.worker_url}</dd>
              <dt className="text-muted-foreground">Data folder</dt>
              <dd className="font-mono break-all">{s.data_dir}</dd>
              <dt className="text-muted-foreground">Background jobs</dt>
              <dd data-testid="desktop-jobs">
                {s.jobs_paused ? "paused · " : ""}
                {jobsText(s)}
              </dd>
            </dl>
            <div className="flex flex-wrap items-center gap-4">
              <label className="flex items-center gap-2 text-xs">
                <input
                  type="checkbox"
                  checked={s.jobs_paused}
                  onChange={(e) => void act(e.target.checked ? "Jobs paused" : "Jobs resumed", () => api.setJobsPaused(e.target.checked))}
                  data-testid="desktop-pause-jobs"
                />
                Pause background jobs
              </label>
              <label className="flex items-center gap-2 text-xs">
                <input
                  type="checkbox"
                  checked={s.autostart_enabled}
                  onChange={(e) => void act("Saved", () => api.setAutostart(e.target.checked))}
                  data-testid="desktop-autostart"
                />
                Start at login (in the tray)
              </label>
            </div>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" variant="outline" disabled={busy} onClick={() => void act("Scans queued", () => api.rescanAllSources())}>
                <RefreshCw className="h-3.5 w-3.5" /> Rescan all sources
              </Button>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => void act("Worker restarted", () => api.restartWorker())}>
                <RotateCw className="h-3.5 w-3.5" /> Restart worker
              </Button>
              <Button size="sm" variant="outline" onClick={() => void act("Opened", () => api.openDataFolder())}>
                <FolderOpen className="h-3.5 w-3.5" /> Open data folder
              </Button>
            </div>
            <p className="text-xs text-muted-foreground">
              Closing the window keeps the worker running in the menu bar / system tray. Quit from the tray to stop it.
            </p>
          </>
        )}
      </CardContent>
    </Card>
  );
}
