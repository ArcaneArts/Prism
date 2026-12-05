import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { FeatureSettingsDto } from "@prism/api-client";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Switch, toast } from "@prism/ui";
import { queryKeys, useFeatureSettings } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { AcoustIdDialog } from "./AcoustIdDialog";

type FlagKey =
  | "online_metadata_enabled"
  | "acoustid_enabled"
  | "keyframe_hashing_enabled"
  | "intro_detection_enabled"
  | "loudness_analysis_enabled"
  | "tmdb_collection_grouping_enabled";

const FLAGS: { key: FlagKey; testid: string; label: string; hint: string }[] = [
  {
    key: "online_metadata_enabled",
    testid: "feature-online-toggle",
    label: "Online matching for music and books",
    hint: "Looks up music with no artist tag on MusicBrainz and books on Open Library. Close calls go to Pending.",
  },
  {
    key: "acoustid_enabled",
    testid: "feature-acoustid-toggle",
    label: "AcoustID audio fingerprinting",
    hint: "Fingerprints untagged music on this machine and looks it up on AcoustID. Matches go to Pending.",
  },
  {
    key: "keyframe_hashing_enabled",
    testid: "feature-keyframe-toggle",
    label: "Video keyframe hashing",
    hint: "Compares unidentified videos with your identified ones by keyframe.",
  },
  {
    key: "intro_detection_enabled",
    testid: "feature-intro-toggle",
    label: "Intro and credits detection",
    hint: "Finds intros and credits for Skip Intro and Skip Credits.",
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
    label: "Movie series",
    hint: "Groups movie series into collections: TMDB box sets, and numbered sequels like Toy Story 2.",
  },
];

export type SaveFeatures = (
  patch: Partial<Record<FlagKey, boolean>> & { acoustid_api_key?: string; acoustid_base_url?: string }
) => Promise<boolean>;

/** Identification helpers and background analysis switches. */
export function FeatureSettings() {
  const qc = useQueryClient();
  const settings = useFeatureSettings().data;
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);

  const save: SaveFeatures = async (patch) => {
    setError(null);
    try {
      const next = await prismClient.updateFeatureSettings(patch);
      qc.setQueryData<FeatureSettingsDto>(queryKeys.featureSettings(), next);
      await qc.invalidateQueries({ queryKey: queryKeys.pending() });
      return true;
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not save settings");
      return false;
    }
  };

  async function analyzeNow() {
    setError(null);
    try {
      const r = await prismClient.analyzeFingerprints(null);
      toast(`Queued ${r.queued} file${r.queued === 1 ? "" : "s"}`);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not queue analysis");
    }
  }

  return (
    <Card data-testid="feature-settings-card">
      <CardHeader>
        <CardTitle className="text-sm">Analysis</CardTitle>
      </CardHeader>
      <CardContent className="space-y-5">
        {settings && (
          <>
            <div className="grid gap-3 md:grid-cols-2">
              {FLAGS.map((f) => (
                <Switch
                  key={f.key}
                  title={f.hint}
                  label={<span className="font-medium">{f.label}</span>}
                  checked={Boolean(settings[f.key])}
                  onChange={(e) => {
                    // Optimistic, so the switch follows the click right away.
                    qc.setQueryData<FeatureSettingsDto>(queryKeys.featureSettings(), { ...settings, [f.key]: e.target.checked });
                    void save({ [f.key]: e.target.checked });
                  }}
                  data-testid={f.testid}
                />
              ))}
            </div>
            <div className="flex flex-wrap items-center gap-2 text-sm">
              <span className="mr-auto flex items-center gap-2">
                AcoustID key
                <Badge variant={settings.acoustid_key_configured ? "secondary" : "outline"}>
                  {settings.acoustid_key_configured ? "configured" : "not set"}
                </Badge>
              </span>
              <Button size="sm" variant="outline" onClick={() => setEditing(true)} data-testid="acoustid-edit-btn">
                {settings.acoustid_key_configured ? "Change key" : "Set key"}
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={!settings.acoustid_enabled && !settings.keyframe_hashing_enabled}
                onClick={() => void analyzeNow()}
                data-testid="fingerprint-backfill-btn"
              >
                Analyze library now
              </Button>
            </div>
            {editing && <AcoustIdDialog settings={settings} save={save} error={error} onClose={() => setEditing(false)} />}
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
