import { useState } from "react";
import { Search } from "lucide-react";
import type { IdentifyCandidateDto, IdentifySuggestionDto } from "@prism/api-client";
import { Button, Dialog, Input, errorText } from "@prism/ui";
import { prismClient } from "../../../lib/store";
import { CandidateList } from "./CandidateList";
import { KIND_TABS, PERSON_LABEL, QUERY_PLACEHOLDER, inferIdentifyKind, itemKindFor, type IdentifySearchKind } from "./kinds";
import { SuggestionList } from "./SuggestionList";

export interface IdentifyDialogProps {
  /** Shown beside the title: the file, or the title being fixed. */
  filename: string;
  /** Heading; "Identify" for a file, "Fix match" for a title. */
  heading?: string;
  /** Only these kinds can be searched (one hides the kind buttons). */
  kinds?: IdentifySearchKind[];
  /** Fixing a whole show: TV results name the show, with no season or episode to pick. */
  wholeShow?: boolean;
  initialKind?: IdentifySearchKind;
  /** Prefilled search: the title ingest parsed, not the raw file name. */
  initialQuery?: string;
  /** Prefilled artist (music) or author (books). */
  initialPerson?: string;
  onSelect: (candidate: IdentifyCandidateDto) => void;
  onClose: () => void;
  /** A pending file whose suggestions are offered above the search. */
  sourceObjectId?: string;
  onApplySuggestion?: (suggestion: IdentifySuggestionDto) => Promise<void> | void;
}

export function IdentifyDialog({
  filename,
  heading = "Identify",
  kinds,
  wholeShow = false,
  initialKind,
  initialQuery = "",
  initialPerson = "",
  onSelect,
  onClose,
  sourceObjectId,
  onApplySuggestion,
}: IdentifyDialogProps) {
  const [kind, setKind] = useState<IdentifySearchKind>(initialKind ?? kinds?.[0] ?? inferIdentifyKind(filename));
  const tabs = kinds ? KIND_TABS.filter((t) => kinds.includes(t.id)) : KIND_TABS;
  const pickEpisode = kind === "tv" && !wholeShow;
  const [query, setQuery] = useState(initialQuery);
  const [person, setPerson] = useState(initialPerson);
  const [season, setSeason] = useState("1");
  const [episode, setEpisode] = useState("1");
  const [results, setResults] = useState<IdentifyCandidateDto[]>([]);
  const [searched, setSearched] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const personLabel = PERSON_LABEL[kind];

  async function handleSearch(e: React.FormEvent) {
    e.preventDefault();
    if (!query.trim()) return;
    setLoading(true);
    setError(null);
    try {
      setResults(await prismClient.identifySearch(kind, query.trim(), personLabel ? person : undefined));
      setSearched(true);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setLoading(false);
    }
  }

  function pick(cand: IdentifyCandidateDto) {
    onSelect({
      ...cand,
      item_kind: kind === "tv" && wholeShow ? "series" : itemKindFor(kind),
      season_number: pickEpisode ? Number(season) || 1 : null,
      episode_number: pickEpisode ? Number(episode) || 1 : null,
    });
  }

  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      title={
        <span className="flex min-w-0 items-baseline gap-2">
          {heading} <span className="truncate text-xs font-normal text-muted-foreground">{filename}</span>
        </span>
      }
      onSubmit={handleSearch}
      error={error}
      bodyClassName="space-y-5"
      data-testid="identify-modal"
    >
      <div className="space-y-3">
        <div className={tabs.length > 1 || pickEpisode ? "flex flex-wrap items-center gap-1.5" : "hidden"}>
          {tabs.length > 1 && tabs.map((t) => (
            <Button
              key={t.id}
              type="button"
              size="sm"
              variant={kind === t.id ? "default" : "outline"}
              onClick={() => {
                setKind(t.id);
                setResults([]);
                setSearched(false);
              }}
              data-testid={`identify-kind-${t.id}`}
            >
              <t.icon className="h-3.5 w-3.5" /> {t.label}
            </Button>
          ))}
          {pickEpisode && (
            <div className="ml-auto flex items-center gap-1.5 text-xs">
              <span>S</span>
              <Input aria-label="Season" className="h-8 w-14" value={season} onChange={(e) => setSeason(e.target.value)} />
              <span>E</span>
              <Input aria-label="Episode" className="h-8 w-14" value={episode} onChange={(e) => setEpisode(e.target.value)} />
            </div>
          )}
        </div>
        <div className="flex flex-col gap-2 sm:flex-row">
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={QUERY_PLACEHOLDER[kind]}
            aria-label={QUERY_PLACEHOLDER[kind]}
            data-testid="identify-search-input"
          />
          {personLabel && (
            <Input
              value={person}
              onChange={(e) => setPerson(e.target.value)}
              placeholder={personLabel}
              aria-label={personLabel}
              className="sm:max-w-[40%]"
              data-testid="identify-person-input"
            />
          )}
          <Button type="submit" disabled={loading} data-testid="identify-search-btn">
            <Search className="h-4 w-4" />
            {loading ? "Searching…" : "Search"}
          </Button>
        </div>
      </div>

      {sourceObjectId && onApplySuggestion && (
        <SuggestionList sourceObjectId={sourceObjectId} onApply={onApplySuggestion} />
      )}
      <CandidateList results={results} kind={kind} onPick={pick} />
      {searched && results.length === 0 && <p className="text-sm text-muted-foreground">No matches.</p>}
    </Dialog>
  );
}
