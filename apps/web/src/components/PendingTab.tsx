import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FileAudio, FileVideo, Fingerprint, Play, Sparkles } from "lucide-react";
import type { IdentifyCandidateDto, IdentifySuggestionDto, PendingObjectDto } from "@prism/api-client";
import { Badge, Button, Card } from "@prism/ui";
import { prismClient } from "../lib/store";
import { IdentifyModal } from "./IdentifyModal";

interface PendingTabProps {
  onPlayItem: (item: { id: string; title: string }) => void;
}

export function PendingTab({ onPlayItem }: PendingTabProps) {
  const qc = useQueryClient();
  const [matchingObj, setMatchingObj] = useState<PendingObjectDto | null>(null);

  const pendingQuery = useQuery({
    queryKey: ["pending"],
    queryFn: () => prismClient.getPending(),
  });

  async function handleManualIdentify(cand: IdentifyCandidateDto) {
    if (!matchingObj?.item_id) return;
    await prismClient.identifyItem(matchingObj.item_id, {
      provider: cand.provider,
      external_id: cand.external_id,
      item_kind: cand.item_kind,
      title: cand.title,
      year: cand.year,
      season_number: cand.season_number,
      episode_number: cand.episode_number,
    });
    setMatchingObj(null);
    await qc.invalidateQueries({ queryKey: ["pending"] });
    await qc.invalidateQueries({ queryKey: ["watch-home"] });
  }

  async function handleApplySuggestion(s: IdentifySuggestionDto) {
    if (!matchingObj) return;
    await prismClient.applyIdentifySuggestion(matchingObj.source_object_id, s.id);
    setMatchingObj(null);
    await qc.invalidateQueries({ queryKey: ["pending"] });
    await qc.invalidateQueries({ queryKey: ["watch-home"] });
    await qc.invalidateQueries({ queryKey: ["listen-home"] });
  }

  return (
    <div className="space-y-4" data-testid="pending-tab">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-xl font-bold">Pending Processing & Uncategorized</h1>
          <p className="text-xs text-muted-foreground">
            Files are playable immediately by filename while background identification runs. Prism
            never moves or renames your source files.
          </p>
        </div>
        <Button size="sm" variant="outline" onClick={() => pendingQuery.refetch()} data-testid="pending-refresh-btn">
          Refresh
        </Button>
      </div>

      {pendingQuery.data && pendingQuery.data.length === 0 ? (
        <Card className="p-8 text-center text-sm text-muted-foreground">
          All discovered files have been categorized.
        </Card>
      ) : (
        <div className="space-y-2">
          {pendingQuery.data?.map((obj) => (
            <Card
              key={`${obj.source_object_id}:${obj.library_id ?? ""}`}
              className="p-3.5 flex flex-wrap items-center justify-between gap-3"
              data-testid={`pending-row-${obj.filename}`}
            >
              <div className="flex items-center gap-3 min-w-0">
                {obj.detected_kind === "audio" ? (
                  <FileAudio className="h-5 w-5 text-violet-400 shrink-0" />
                ) : (
                  <FileVideo className="h-5 w-5 text-violet-400 shrink-0" />
                )}
                <div className="min-w-0">
                  <div className="font-medium text-sm truncate">{obj.filename}</div>
                  <div className="text-xs text-muted-foreground truncate">
                    {obj.relative_path} · {(obj.size_bytes / 1024).toFixed(1)} KB
                  </div>
                </div>
              </div>
              <div className="flex items-center gap-2">
                <Badge variant="outline">{obj.detected_kind}</Badge>
                <Badge
                  variant={obj.processing_state === "uncategorized" ? "warning" : "secondary"}
                >
                  {obj.processing_state}
                </Badge>
                {(obj.suggestion_count ?? 0) > 0 && (
                  <Badge variant="success" data-testid={`pending-suggestions-${obj.filename}`}>
                    <Fingerprint className="h-3 w-3 mr-1" />
                    {obj.suggestion_count} {obj.suggestion_count === 1 ? "match" : "matches"}
                  </Badge>
                )}
                {obj.item_id && (obj.detected_kind === "video" || obj.detected_kind === "audio") && (
                  <>
                    {obj.detected_kind === "video" && (
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => onPlayItem({ id: obj.item_id!, title: obj.filename })}
                      data-testid={`pending-play-${obj.filename}`}
                    >
                      <Play className="h-3.5 w-3.5 fill-current" /> Play
                    </Button>
                    )}
                    <Button
                      size="sm"
                      onClick={() => setMatchingObj(obj)}
                      data-testid={`pending-identify-${obj.filename}`}
                    >
                      <Sparkles className="h-3.5 w-3.5" /> Identify
                    </Button>
                  </>
                )}
              </div>
            </Card>
          ))}
        </div>
      )}

      {matchingObj && (
        <IdentifyModal
          filename={matchingObj.filename}
          sourceObjectId={matchingObj.source_object_id}
          onApplySuggestion={handleApplySuggestion}
          onSelect={handleManualIdentify}
          onClose={() => setMatchingObj(null)}
        />
      )}
    </div>
  );
}
