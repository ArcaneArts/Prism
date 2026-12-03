import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Fingerprint } from "lucide-react";
import type { FeatureSettingsDto } from "@prism/api-client";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Input } from "@prism/ui";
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
    label: "Intro / credits detection",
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
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not save settings");
    }
  };

  return (
    <Card data-testid="feature-settings-card">
      <CardHeader>
        <CardTitle className="text-sm flex items-center gap-2">
          <Fingerprint className="h-4 w-4" /> Analysis & identification helpers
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
                <label key={f.key} className="flex items-start gap-2 text-sm">
                  <input
                    type="checkbox"
                    className="mt-1"
                    checked={Boolean(settings[f.key])}
                    onChange={(e) => {
                      // Optimistic, so the toggle reflects the click immediately.
                      qc.setQueryData<FeatureSettingsDto>(["feature-settings"], { ...settings, [f.key]: e.target.checked });
                      void save({ [f.key]: e.target.checked });
                    }}
                    data-testid={f.testid}
                  />
                  <span>
                    <span className="font-medium">{f.label}</span>
                    <span className="block text-xs text-muted-foreground">{f.hint}</span>
                  </span>
                </label>
              ))}
            </div>
            <form
              className="grid gap-2 md:grid-cols-[1fr_1fr_auto] items-end border-t border-zinc-800 pt-3"
              onSubmit={(e) => {
                e.preventDefault();
                void save({ acoustid_base_url: baseUrl.trim(), ...(apiKey.trim() ? { acoustid_api_key: apiKey.trim() } : {}) });
                setApiKey("");
              }}
            >
              <label className="text-xs space-y-1">
                <span className="text-muted-foreground">
                  AcoustID API key {settings.acoustid_key_configured && <Badge variant="secondary">configured</Badge>}
                </span>
                <Input
                  type="password"
                  placeholder={settings.acoustid_key_configured ? "•••••••• (unchanged)" : "Application API key"}
                  value={apiKey}
                  onChange={(e) => setApiKey(e.target.value)}
                  data-testid="acoustid-api-key"
                />
              </label>
              <label className="text-xs space-y-1">
                <span className="text-muted-foreground">AcoustID base URL (blank = api.acoustid.org)</span>
                <Input
                  placeholder="https://api.acoustid.org"
                  value={baseUrl}
                  onChange={(e) => setBaseUrl(e.target.value)}
                  data-testid="acoustid-base-url"
                />
              </label>
              <Button type="submit" size="sm" data-testid="save-acoustid-settings">
                Save
              </Button>
            </form>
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
              <span className="text-xs text-muted-foreground">Analysis only reads your files; nothing is moved or modified.</span>
            </div>
          </>
        )}
        {error && (
          <p className="text-xs text-red-400" data-testid="feature-settings-error">
            {error}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
