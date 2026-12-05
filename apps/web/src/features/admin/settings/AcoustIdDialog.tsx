import { useState } from "react";
import type { FeatureSettingsDto } from "@prism/api-client";
import { Button, Dialog, Field, Input } from "@prism/ui";
import type { SaveFeatures } from "./FeatureSettings";

export function AcoustIdDialog({
  settings,
  save,
  error,
  onClose,
}: {
  settings: FeatureSettingsDto;
  save: SaveFeatures;
  error: string | null;
  onClose: () => void;
}) {
  const [apiKey, setApiKey] = useState("");
  const [baseUrl, setBaseUrl] = useState(settings.acoustid_base_url ?? "");
  return (
    <Dialog
      open
      onClose={onClose}
      title="AcoustID"
      onSubmit={async () => {
        const key = apiKey.trim();
        if (await save({ acoustid_base_url: baseUrl.trim(), ...(key ? { acoustid_api_key: key } : {}) })) onClose();
      }}
      error={error}
      footer={
        <>
          <Button type="button" size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" data-testid="save-acoustid-settings">
            Save
          </Button>
        </>
      }
    >
      <Field
        label="API key"
        hint={
          <>
            An application key from{" "}
            <a className="underline" href="https://acoustid.org/new-application" target="_blank" rel="noreferrer">
              acoustid.org/new-application
            </a>
            . The user key on your AcoustID profile only submits fingerprints and is rejected for lookups.
          </>
        }
      >
        <Input
          type="password"
          placeholder={settings.acoustid_key_configured ? "Unchanged" : "Application API key"}
          value={apiKey}
          onChange={(e) => setApiKey(e.target.value)}
          data-testid="acoustid-api-key"
        />
      </Field>
      <Field label="Base URL">
        <Input
          placeholder="https://api.acoustid.org"
          value={baseUrl}
          onChange={(e) => setBaseUrl(e.target.value)}
          data-testid="acoustid-base-url"
        />
      </Field>
    </Dialog>
  );
}
