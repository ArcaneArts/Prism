import { BookOpen, Film, Music } from "lucide-react";
import type { IdentifyCandidateDto } from "@prism/api-client";
import { Badge, List, ListRow } from "@prism/ui";
import { CoverThumb } from "../CoverThumb";
import { PROVIDER_LABEL, type IdentifySearchKind } from "./kinds";

/** Search results as tiles with the cover beside the text. */
export function CandidateList({
  results,
  kind,
  onPick,
}: {
  results: IdentifyCandidateDto[];
  kind: IdentifySearchKind;
  onPick: (candidate: IdentifyCandidateDto) => void;
}) {
  if (results.length === 0) return null;
  const Fallback = kind === "ebook" || kind === "audiobook" ? BookOpen : kind === "track" ? Music : Film;
  return (
    <List title="Results">
      {results.map((cand) => (
        <ListRow
          key={`${cand.provider}:${cand.external_id}`}
          onClick={() => onPick(cand)}
          data-testid={`identify-result-${cand.external_id}`}
          leading={<CoverThumb url={cand.poster_url} icon={Fallback} />}
          title={
            <span className="flex min-w-0 items-center gap-2">
              <span className="truncate">{cand.title}</span>
              {cand.year && <span className="shrink-0 text-xs font-normal text-muted-foreground">{cand.year}</span>}
            </span>
          }
          detail={cand.overview ?? undefined}
          trailing={<Badge variant="outline">{PROVIDER_LABEL[cand.provider] ?? cand.provider}</Badge>}
        />
      ))}
    </List>
  );
}
