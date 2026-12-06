import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { CastConfigResponse } from "@prism/api-client";
import { Button, Dialog, Field, Input, toast } from "@prism/ui";
import { queryKeys, useCastConfig } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { useSubmit } from "../shared";

/** Sets or clears the Cast app ID senders launch. Unset means Google's Default Media Receiver. */
export function CastReceiverDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const config = useCastConfig().data;
  const stored = config?.source === "setting" ? (config.receiver_app_id ?? "") : "";
  const [appId, setAppId] = useState<string | null>(null);
  const value = appId ?? stored;
  const receiverUrl = `${new URL(prismClient.baseUrl).origin}${config?.receiver_path ?? "/cast-receiver/"}`;

  const save = async (next: string | null) => {
    const r = await prismClient.updateCastSettings({ receiver_app_id: next });
    qc.setQueryData<CastConfigResponse>(queryKeys.admin.cast(), r);
    return r;
  };
  const apply = useSubmit(async () => {
    const r = await save(value.trim() || null);
    toast(r.receiver_app_id ? `Casts now launch receiver ${r.receiver_app_id}` : "Casts use the Default Media Receiver");
    onClose();
  });
  const clear = useSubmit(async () => {
    const r = await save(null);
    toast(r.receiver_app_id ? `Using ${r.receiver_app_id} from PRISM_CAST_APP_ID` : "Casts use the Default Media Receiver");
    onClose();
  });
  const busy = apply.busy || clear.busy;

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(receiverUrl);
      toast("Receiver URL copied");
    } catch {
      toast("Couldn't copy the receiver URL");
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Chromecast receiver"
      onSubmit={() => void apply.submit()}
      error={apply.error ?? clear.error}
      footer={
        <>
          {config?.source === "setting" && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="mr-auto text-destructive"
              disabled={busy}
              onClick={() => void clear.submit()}
              data-testid="cast-receiver-clear"
            >
              Clear
            </Button>
          )}
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy || !config} data-testid="cast-receiver-save">
            {apply.busy ? "Saving…" : "Save"}
          </Button>
        </>
      }
      data-testid="cast-receiver-dialog"
    >
      <div className="space-y-4">
        <p className="text-sm text-muted-foreground">
          With a receiver app ID, Chromecasts run Prism's own receiver. It reads S3 media straight from the bucket and
          decrypts it on the TV, so this server sends no media bytes. Without one, casts use Google's Default Media
          Receiver and stream through this server.
        </p>
        <Field label="Receiver URL" hint="Register this as the app's receiver URL in the Google Cast SDK Developer Console.">
          <div className="flex gap-2">
            <Input readOnly value={receiverUrl} className="font-mono" onFocus={(e) => e.currentTarget.select()} data-testid="cast-receiver-url" />
            <Button type="button" variant="outline" size="sm" onClick={() => void copy()}>
              Copy
            </Button>
          </div>
        </Field>
        <Field
          label="App ID"
          hint={
            config?.source === "env"
              ? `PRISM_CAST_APP_ID sets ${config.receiver_app_id}. A value here takes its place.`
              : "8 hexadecimal characters from the console. Leave empty for the Default Media Receiver."
          }
        >
          <Input
            value={value}
            onChange={(e) => setAppId(e.target.value)}
            placeholder="1A2B3C4D"
            maxLength={8}
            spellCheck={false}
            autoCapitalize="characters"
            className="font-mono uppercase"
            data-testid="cast-receiver-app-id"
          />
        </Field>
      </div>
    </Dialog>
  );
}
