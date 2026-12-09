import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { MetricsSettingsDto, MetricsTokenResponse } from "@prism/api-client";
import { Button, Dialog, Field, Input, toast } from "@prism/ui";
import { queryKeys, useMetricsSettings } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { useSubmit } from "../shared";

function scrapeConfig(url: URL, token: string) {
  return [
    "scrape_configs:",
    "  - job_name: prism",
    `    scheme: ${url.protocol.replace(":", "")}`,
    "    metrics_path: /metrics",
    "    authorization:",
    `      credentials: ${token}`,
    "    static_configs:",
    `      - targets: ["${url.host}"]`,
  ].join("\n");
}

/** Turn `/metrics` on or off and hand out the scrape token, which is shown only once. */
export function MetricsDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const settings = useMetricsSettings().data;
  const [token, setToken] = useState<string | null>(null);
  const server = new URL(prismClient.baseUrl);

  const apply = (r: MetricsTokenResponse) => {
    qc.setQueryData<MetricsSettingsDto>(queryKeys.admin.metrics(), { enabled: r.enabled, path: r.path });
    setToken(r.token ?? null);
  };
  const turnOn = useSubmit(async () => apply(await prismClient.updateMetricsSettings(true)));
  const rotate = useSubmit(async () => {
    apply(await prismClient.rotateMetricsToken());
    toast("New token made. The old one no longer works.");
  });
  const turnOff = useSubmit(async () => {
    apply(await prismClient.updateMetricsSettings(false));
    toast("Metrics turned off");
    onClose();
  });
  const error = turnOn.error ?? rotate.error ?? turnOff.error;
  const busy = turnOn.busy || rotate.busy || turnOff.busy;

  const copy = async (text: string, what: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast(`${what} copied`);
    } catch {
      toast(`Couldn't copy the ${what.toLowerCase()}`);
    }
  };

  const on = settings?.enabled ?? false;
  const footer = on ? (
    <>
      <Button type="button" variant="ghost" size="sm" className="mr-auto text-destructive" disabled={busy} onClick={() => void turnOff.submit()} data-testid="metrics-turn-off">
        Turn off
      </Button>
      <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void rotate.submit()} data-testid="metrics-rotate">
        New token
      </Button>
      <Button type="button" size="sm" onClick={onClose}>
        Done
      </Button>
    </>
  ) : (
    <>
      <Button type="button" variant="ghost" size="sm" onClick={onClose}>
        Cancel
      </Button>
      <Button type="submit" size="sm" disabled={busy || !settings} data-testid="metrics-turn-on">
        {turnOn.busy ? "Turning on…" : "Turn on"}
      </Button>
    </>
  );

  return (
    <Dialog
      open
      onClose={onClose}
      title="Prometheus metrics"
      onSubmit={on ? undefined : () => void turnOn.submit()}
      error={error}
      footer={footer}
      data-testid="metrics-dialog"
    >
      {!on && (
        <p className="text-sm text-muted-foreground">
          Prometheus can scrape request counts and latency, bytes served, jobs, transcodes, Watch Together rooms and
          library storage from <span className="select-text font-mono">{server.origin}/metrics</span>. You get a scrape token to put
          in its config.
        </p>
      )}
      {on && (
        <div className="space-y-4">
          {token ? (
            <Field label="Scrape token" hint="Shown once. Prism keeps only a hash of it.">
              <div className="flex gap-2">
                <Input readOnly value={token} className="font-mono" onFocus={(e) => e.currentTarget.select()} data-testid="metrics-token" />
                <Button type="button" variant="outline" size="sm" onClick={() => void copy(token, "Token")}>
                  Copy
                </Button>
              </div>
            </Field>
          ) : (
            <p className="text-sm text-muted-foreground">
              Metrics are on. The token was shown when it was made; make a new one if it's lost.
            </p>
          )}
          <Field label="prometheus.yml">
            <div className="relative">
              <pre className="overflow-auto rounded-md bg-muted p-3 pr-16 text-[11px] leading-relaxed" data-testid="metrics-config">
                {scrapeConfig(server, token ?? "<scrape token>")}
              </pre>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="absolute right-1 top-1"
                onClick={() => void copy(scrapeConfig(server, token ?? "<scrape token>"), "Config")}
              >
                Copy
              </Button>
            </div>
          </Field>
        </div>
      )}
    </Dialog>
  );
}
