import { useState } from "react";
import { Button, Field, Input } from "@prism/ui";

const withScheme = (address: string) => (/^https?:\/\//i.test(address) ? address : `http://${address}`);

/** The worker URL the app talks to; "Connect" switches to it. */
export function ServerField({ serverUrl, unreachable, onConnect }: { serverUrl: string; unreachable: boolean; onConnect: (url: string) => void }) {
  const [url, setUrl] = useState(serverUrl);
  return (
    <div className="space-y-1.5">
      <Field label="Server">
        <form className="flex gap-2" onSubmit={(event) => { event.preventDefault(); onConnect(withScheme(url.trim())); }}>
          <Input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="http://127.0.0.1:8420" inputMode="url" autoCapitalize="off" autoCorrect="off" data-testid="worker-url-input" />
          <Button type="submit" variant="outline" disabled={!url.trim()}>
            Connect
          </Button>
        </form>
      </Field>
      {unreachable && <p className="text-xs text-red-400">Can't reach {serverUrl}</p>}
    </div>
  );
}
