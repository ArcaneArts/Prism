import { useCallback, useEffect, useState } from "react";
import type { DeviceCodeStartResponse } from "@prism/api-client";
import { RefreshCw, Server, Tv } from "lucide-react";
import { Button, Card, errorText } from "@prism/ui";
import { AmbientWaves } from "../../effects";
import { ServerField } from "../auth/ServerField";
import { useServerInfo } from "../../lib/queries";
import { prismClient, useAuthStore } from "../../lib/store";
import { tvDeviceId, tvPlatformName } from "./tvMode";

/** 10-foot TV sign-in screen: shows QR + 8-character code and polls until approved. */
export function TvAuthScreen() {
  const { serverUrl, setServerUrl, setAuth } = useAuthStore();
  const info = useServerInfo(serverUrl);
  const [started, setStarted] = useState<DeviceCodeStartResponse | null>(null);
  const [statusNote, setStatusNote] = useState<string>("Waiting for approval…");
  const [error, setError] = useState<string | null>(null);
  const [editingServer, setEditingServer] = useState(false);
  const [busy, setBusy] = useState(false);

  const requestNewCode = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      const { platform, deviceName } = tvPlatformName();
      const res = await prismClient.startDeviceCode({
        device_id: tvDeviceId(),
        device_name: deviceName,
        platform,
      });
      setStarted(res);
      setStatusNote("Scan the QR code or enter this code in Settings → General → Link a TV.");
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void requestNewCode();
  }, [serverUrl, requestNewCode]);

  useEffect(() => {
    if (!started) return;
    let cancelled = false;
    const intervalMs = Math.max(1500, started.interval_secs * 1000);
    const timer = window.setInterval(async () => {
      try {
        const res = await prismClient.pollDeviceCode({ device_code: started.device_code });
        if (cancelled) return;
        if (res.status === "approved" && res.auth) {
          setAuth(res.auth, info.data?.worker_id);
        } else if (res.status === "denied") {
          setStatusNote("Sign-in declined. Requesting a new code…");
          void requestNewCode();
        } else if (res.status === "expired") {
          setStatusNote("Code expired. Requesting a new code…");
          void requestNewCode();
        }
      } catch {
        // Transient network hiccups wait for the next poll.
      }
    }, intervalMs);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [started, info.data?.worker_id, requestNewCode, setAuth]);

  const qrSrc = started
    ? prismClient.absoluteUrl(`/api/v1/auth/device/qr?data=${encodeURIComponent(started.verification_url_complete)}`)
    : null;

  return (
    <div
      className="relative flex min-h-dvh items-center justify-center overflow-hidden bg-background p-8 text-foreground"
      data-testid="tv-auth-screen"
    >
      <AmbientWaves opacity={0.45} speed={0.25} scale={2.1} rotation={0} />
      <Card className="relative grid w-full max-w-4xl gap-8 border-wash/[0.08] bg-card/85 p-10 shadow-2xl backdrop-blur-xl md:grid-cols-[1fr_auto] md:items-center">
        <div className="space-y-6">
          <div className="flex items-center gap-3">
            <div className="grid size-12 place-items-center rounded-2xl bg-tint-950 text-tint-300">
              <Tv className="size-6" />
            </div>
            <div>
              <h1 className="text-3xl font-bold tracking-tight">Sign in to {info.data?.display_name ?? "Prism"}</h1>
              <p className="text-base text-muted-foreground">{statusNote}</p>
            </div>
          </div>

          {started ? (
            <div className="space-y-3">
              <div
                className="inline-block select-text rounded-2xl bg-wash/[0.06] px-6 py-4 font-mono text-5xl font-bold tracking-[0.18em]"
                data-testid="tv-user-code"
              >
                {started.user_code}
              </div>
              <p className="text-base text-muted-foreground">
                Open <span className="font-medium text-foreground" data-testid="tv-verify-url">{started.verification_url}</span> on your phone or computer.
              </p>
            </div>
          ) : (
            <div className="h-24 rounded-2xl bg-wash/[0.05]" />
          )}

          {error && (
            <p className="text-base text-danger" role="alert" data-testid="tv-auth-error">
              {error}
            </p>
          )}

          {editingServer && (
            <div className="max-w-md pt-2">
              <ServerField
                serverUrl={serverUrl}
                unreachable={info.isError}
                onConnect={(next) => {
                  setServerUrl(next);
                  setEditingServer(false);
                }}
              />
            </div>
          )}

          <div className="flex flex-wrap gap-3 pt-2">
            <Button
              size="lg"
              variant="secondary"
              disabled={busy}
              onClick={() => void requestNewCode()}
              className="focus-visible:scale-105 focus-visible:ring-4 focus-visible:ring-ring"
              data-tv-autofocus
              data-testid="tv-new-code"
            >
              <RefreshCw className="size-5" />
              New code
            </Button>
            <Button
              size="lg"
              variant="ghost"
              onClick={() => setEditingServer((v) => !v)}
              className="focus-visible:scale-105 focus-visible:ring-4 focus-visible:ring-ring"
              data-testid="tv-change-server"
            >
              <Server className="size-5" />
              Server ({serverUrl.replace(/^https?:\/\//, "")})
            </Button>
          </div>
        </div>

        {qrSrc && (
          <div className="flex flex-col items-center gap-3">
            <div className="overflow-hidden rounded-2xl bg-white p-4 shadow-xl">
              <img src={qrSrc} alt="Scan to sign in" className="size-56" data-testid="tv-qr-code" />
            </div>
            <span className="text-sm text-muted-foreground">Scan with your camera</span>
          </div>
        )}
      </Card>
    </div>
  );
}
