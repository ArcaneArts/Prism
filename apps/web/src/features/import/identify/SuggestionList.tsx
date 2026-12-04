import { useState } from "react";
import { Fingerprint, Sparkles } from "lucide-react";
import type { IdentifySuggestionDto } from "@prism/api-client";
import { Badge, List, ListRow, errorText } from "@prism/ui";
import { useIdentifySuggestions } from "../../../lib/queries";
import { PROVIDER_LABEL } from "./kinds";

const OFFLINE_PROVIDERS = new Set(["acoustid", "keyframe_hash"]);

/** Fingerprint, keyframe and online suggestions for a pending file, strongest first. */
export function SuggestionList({
  sourceObjectId,
  onApply,
}: {
  sourceObjectId: string;
  onApply: (suggestion: IdentifySuggestionDto) => Promise<void> | void;
}) {
  const q = useIdentifySuggestions(sourceObjectId);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const data = q.data;
  if (!data || (data.suggestions.length === 0 && !data.analysis_pending)) return null;

  async function apply(s: IdentifySuggestionDto) {
    if (busy) return;
    setBusy(s.id);
    setError(null);
    try {
      await onApply(s);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(null);
    }
  }

  return (
    <div data-testid="identify-suggestions">
      <List title={data.analysis_pending ? "Suggestions · analyzing…" : "Suggestions"}>
        {data.suggestions.map((s) => (
          <ListRow
            key={s.id}
            icon={OFFLINE_PROVIDERS.has(s.provider) ? Fingerprint : Sparkles}
            onClick={() => void apply(s)}
            aria-disabled={busy !== null}
            data-testid={`identify-suggestion-${s.external_id}`}
            data-confidence={s.confidence.toFixed(2)}
            title={
              <span className="flex min-w-0 items-center gap-2">
                <span className="truncate">{s.title}</span>
                {s.year && <span className="shrink-0 text-xs font-normal text-muted-foreground">{s.year}</span>}
              </span>
            }
            detail={[s.detail, s.evidence].filter(Boolean).join(" · ")}
            trailing={
              <>
                <Badge variant="outline">{PROVIDER_LABEL[s.provider] ?? s.provider}</Badge>
                <span className="w-10 text-right text-sm font-semibold tabular-nums text-primary">
                  {Math.round(s.confidence * 100)}%
                </span>
              </>
            }
          />
        ))}
      </List>
      {error && <p className="mt-2 text-xs text-red-400">{error}</p>}
    </div>
  );
}
