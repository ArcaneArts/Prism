import { useState, type FormEvent } from "react";
import type { ServerInfoResponse } from "@prism/api-client";
import { Button, Field, Input, errorText } from "@prism/ui";
import { prismClient, useAuthStore } from "../../lib/store";
import { localDeviceDefaults, localDeviceId } from "../offline";

function signInDevice() {
  const { device_name, platform } = localDeviceDefaults();
  const agent = navigator.userAgent;
  const browser = /Edg\//.test(agent) ? "Edge" : /Firefox|FxiOS/.test(agent) ? "Firefox"
    : /Chrome|CriOS/.test(agent) ? "Chrome" : /Safari/.test(agent) ? "Safari" : "Browser";
  const system = /iPhone|iPad|Android|Windows|Mac|Linux/.exec(agent)?.[0];
  return {
    device_id: localDeviceId(),
    device_name: platform === "web" ? (system ? `${browser} on ${system}` : browser) : device_name.replace(/^This /, ""),
    platform,
  };
}

/** Sign in, or on a fresh worker create the owner account and name the worker. */
export function AuthForm({ info, disabled }: { info: ServerInfoResponse | undefined; disabled: boolean }) {
  const setAuth = useAuthStore((s) => s.setAuth);
  const firstRun = info ? !info.initialized : false;
  const [username, setUsername] = useState("admin");
  const [displayName, setDisplayName] = useState("Admin");
  const [password, setPassword] = useState("");
  const [workerName, setWorkerName] = useState("Home Prism");
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      const res = firstRun
        ? await prismClient.bootstrap({ setup_token: null, username, display_name: displayName, password, worker_display_name: workerName })
        : await prismClient.login({
            username,
            password,
            ...signInDevice(),
          });
      setAuth(res, info?.worker_id, firstRun ? workerName : info?.display_name);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <form onSubmit={submit} className="space-y-4">
      {firstRun && (
        <Field label="Server name">
          <Input value={workerName} onChange={(e) => setWorkerName(e.target.value)} required />
        </Field>
      )}
      <Field label="Username">
        <Input value={username} onChange={(e) => setUsername(e.target.value)} required autoCapitalize="off" autoComplete="username" data-testid="auth-username" />
      </Field>
      {firstRun && (
        <Field label="Display name">
          <Input value={displayName} onChange={(e) => setDisplayName(e.target.value)} required data-testid="auth-display-name" />
        </Field>
      )}
      <Field label="Password" hint={firstRun ? "At least 6 characters" : undefined}>
        <Input
          type="password"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          required
          minLength={6}
          autoComplete={firstRun ? "new-password" : "current-password"}
          data-testid="auth-password"
        />
      </Field>
      {error && (
        <p role="alert" className="text-sm text-red-400">
          {error}
        </p>
      )}
      <Button type="submit" className="w-full" disabled={submitting || disabled} data-testid="auth-submit">
        {submitting ? "Signing in…" : firstRun ? "Create account" : "Sign in"}
      </Button>
    </form>
  );
}
