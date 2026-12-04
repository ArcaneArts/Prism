import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Fingerprint } from "lucide-react";
import type { FeatureSettingsDto } from "@prism/api-client";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Dialog, Field, Input } from "@prism/ui";
import { prismClient } from "../lib/store";

type FlagKey =
  | "acoustid_enabled"
  | "keyframe_hashing_enabled"
  | "intro_detection_enabled"
  | "loudness_analysis_enabled"
  | "tmdb_collection_grouping_enabled";

const FLAGS: { key: FlagKey; testid: string; label: string; hint: string }[] = [
  {
    key: "acoustid_enabled",
    testid: "feature-acoustid-toggle",
    label: "AcoustID audio fingerprinting",
    hint: "Untagged music is fingerprinted locally (Chromaprint) and looked up on AcoustID; matches appear in Pending.",
  },
  {
    key: "keyframe_hashing_enabled",
    testid: "feature-keyframe-toggle",
    label: "Video keyframe hashing",
    hint: "Unidentified videos are compared with your identified library by perceptual keyframe hashes.",
  },
  {
    key: "intro_detection_enabled",
    testid: "feature-intro-toggle",
    label: "Intro and credits detection",
    hint: "Chapter markers and cross-episode audio matching for Skip Intro / Skip Credits.",
  },
  {
    key: "loudness_analysis_enabled",
    testid: "feature-loudness-toggle",
    label: "Loudness analysis (EBU R128)",
    hint: "Measures music without ReplayGain tags for volume normalization.",
  },
  {
    key: "tmdb_collection_grouping_enabled",
    testid: "feature-collections-toggle",
    label: "TMDB collection grouping",
    hint: "Groups movies into their TMDB box sets.",
  },
];

/** Admin: opt-in identification helpers and background analysis flags. */
export function FeatureSettingsCard() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["feature-settings"], queryFn: () => prismClient.getFeatureSettings() });
  const [apiKey, setApiKey] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const settings = q.data;

  useEffect(() => {
    if (settings) setBaseUrl(settings.acoustid_base_url ?? "");
  }, [settings?.acoustid_base_url]);

  const save = async (patch: Partial<Record<FlagKey, boolean>> & { acoustid_api_key?: string; acoustid_base_url?: string }) => {
    setError(null);
    setMessage(null);
    try {
      const next = await prismClient.updateFeatureSettings(patch);
      qc.setQueryData<FeatureSettingsDto>(["feature-settings"], next);
      await qc.invalidateQueries({ queryKey: ["pending"] });
      setMessage("Saved");
      return true;
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not save settings");
      return false;
    }
  };

  return (
    <Card data-testid="feature-settings-card">
      <CardHeader>
        <CardTitle className="text-sm flex items-center gap-2">
          <Fingerprint className="h-4 w-4" /> Analysis
          {message && <Badge variant="success">{message}</Badge>}
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        {!settings ? (
          <p className="text-xs text-muted-foreground">Loading…</p>
        ) : (
          <>
            <div className="grid gap-3 md:grid-cols-2">
              {FLAGS.map((f) => (
                <label key={f.key} className="flex items-center gap-2 text-sm" title={f.hint}>
                  <input
                    type="checkbox"
                    checked={Boolean(settings[f.key])}
                    onChange={(e) => {
                      // Optimistic, so the toggle reflects the click immediately.
                      qc.setQueryData<FeatureSettingsDto>(["feature-settings"], { ...settings, [f.key]: e.target.checked });
                      void save({ [f.key]: e.target.checked });
                    }}
                    data-testid={f.testid}
                  />
                  <span className="font-medium">{f.label}</span>
                </label>
              ))}
            </div>
            <div className="flex items-center justify-between gap-3 border-t border-zinc-800 pt-3 text-sm">
              <span>
                AcoustID key{" "}
                <Badge variant={settings.acoustid_key_configured ? "secondary" : "outline"}>
                  {settings.acoustid_key_configured ? "configured" : "not set"}
                </Badge>
              </span>
              <Button size="sm" variant="outline" onClick={() => setEditing(true)} data-testid="acoustid-edit-btn">
                {settings.acoustid_key_configured ? "Change" : "Set key"}
              </Button>
            </div>
            <Dialog
              open={editing}
              onClose={() => setEditing(false)}
              title="AcoustID"
              onSubmit={async () => {
                const ok = await save({ acoustid_base_url: baseUrl.trim(), ...(apiKey.trim() ? { acoustid_api_key: apiKey.trim() } : {}) });
                if (ok) {
                  setApiKey("");
                  setEditing(false);
                }
              }}
              error={error}
              footer={
                <>
                  <Button type="button" size="sm" variant="ghost" onClick={() => setEditing(false)}>
                    Cancel
                  </Button>
                  <Button type="submit" size="sm" data-testid="save-acoustid-settings">
                    Save
                  </Button>
                </>
              }
            >
              <Field label="API key">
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
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={!settings.acoustid_enabled && !settings.keyframe_hashing_enabled}
                onClick={async () => {
                  setError(null);
                  try {
                    const r = await prismClient.analyzeFingerprints(null);
                    setMessage(`Queued ${r.queued} file${r.queued === 1 ? "" : "s"}`);
                  } catch (err) {
                    setError(err instanceof Error ? err.message : "Could not queue analysis");
                  }
                }}
                data-testid="fingerprint-backfill-btn"
              >
                Analyze library now
              </Button>
            </div>
          </>
        )}
        {error && !editing && (
          <p className="text-xs text-red-400" data-testid="feature-settings-error">
            {error}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
