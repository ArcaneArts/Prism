import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  BookHeadphones,
  BookOpen,
  Film,
  Fingerprint,
  Mic,
  Music,
  Search,
  Tv,
  X,
} from "lucide-react";
import type { IdentifyCandidateDto, IdentifySuggestionDto } from "@prism/api-client";
import { Badge, Button, Card, Input } from "@prism/ui";
import { prismClient } from "../lib/store";

export type IdentifySearchKind =
  | "movie"
  | "tv"
  | "track"
  | "audiobook"
  | "podcast"
  | "ebook";

export function inferIdentifyKindFromFilename(filename: string): IdentifySearchKind {
  const lower = filename.toLowerCase();
  if (lower.endsWith(".epub") || lower.endsWith(".pdf")) return "ebook";
  if (lower.endsWith(".m4b")) return "audiobook";
  if (
    lower.endsWith(".mp3") ||
    lower.endsWith(".flac") ||
    lower.endsWith(".m4a") ||
    lower.endsWith(".opus") ||
    lower.endsWith(".ogg") ||
    lower.endsWith(".wav")
  ) {
    return lower.includes("podcast") ? "podcast" : "track";
  }
  if (/s\d{1,2}e\d{1,2}/i.test(lower)) return "tv";
  return "movie";
}

interface IdentifyModalProps {
  filename: string;
  initialQuery?: string;
  initialKind?: IdentifySearchKind;
  onSelect: (candidate: IdentifyCandidateDto) => void;
  onClose: () => void;
  /** Pending object whose fingerprint / keyframe-hash suggestions are offered first. */
  sourceObjectId?: string;
  onApplySuggestion?: (suggestion: IdentifySuggestionDto) => Promise<void> | void;
}

const KIND_TABS: { id: IdentifySearchKind; label: string; icon: typeof Film }[] = [
  { id: "movie", label: "Movie", icon: Film },
  { id: "tv", label: "TV", icon: Tv },
  { id: "track", label: "Music", icon: Music },
  { id: "audiobook", label: "Audiobook", icon: BookHeadphones },
  { id: "podcast", label: "Podcast", icon: Mic },
  { id: "ebook", label: "Ebook", icon: BookOpen },
];

export function IdentifyModal({
  filename,
  initialQuery = "",
  initialKind,
  onSelect,
  onClose,
  sourceObjectId,
  onApplySuggestion,
}: IdentifyModalProps) {
  const [kind, setKind] = useState<IdentifySearchKind>(
    initialKind ?? inferIdentifyKindFromFilename(filename)
  );
  const [query, setQuery] = useState(initialQuery);
  const [season, setSeason] = useState("1");
  const [episode, setEpisode] = useState("1");
  const [results, setResults] = useState<IdentifyCandidateDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleSearch(e: React.FormEvent) {
    e.preventDefault();
    if (!query.trim()) return;
    setLoading(true);
    setError(null);
    try {
      const hits = await prismClient.identifySearch(kind, query.trim());
      setResults(hits);
      if (hits.length === 0) setError("No metadata matches found.");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Search failed");
    } finally {
      setLoading(false);
    }
  }

  function resolvedItemKind(): IdentifyCandidateDto["item_kind"] {
    switch (kind) {
      case "tv":
        return "episode";
      case "track":
        return "track";
      case "audiobook":
        return "audiobook";
      case "podcast":
        return "podcast_episode";
      case "ebook":
        return "ebook";
      default:
        return "movie";
    }
  }

  const placeholderByKind: Record<IdentifySearchKind, string> = {
    movie: "Search TMDB for movie title...",
    tv: "Search TMDB for TV series...",
    track: "Search MusicBrainz for track or album...",
    audiobook: "Search OpenLibrary for audiobook...",
    podcast: "Enter owned podcast episode title...",
    ebook: "Search OpenLibrary for book title...",
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 pt-[max(1rem,env(safe-area-inset-top))] pb-[max(1rem,env(safe-area-inset-bottom))] backdrop-blur-sm">
      <Card className="w-full max-w-2xl max-h-[85vh] flex flex-col overflow-hidden border-zinc-800 bg-zinc-950">
        <div className="flex items-center justify-between border-b border-border p-4">
          <div>
            <h2 className="text-base font-semibold">Identify</h2>
            <p className="text-xs text-muted-foreground truncate max-w-lg">{filename}</p>
          </div>
          <Button variant="ghost" size="icon" onClick={onClose}>
            <X className="h-4 w-4" />
          </Button>
        </div>

        <form onSubmit={handleSearch} className="p-4 border-b border-border space-y-3">
          <div className="flex flex-wrap gap-1.5">
            {KIND_TABS.map((t) => {
              const Icon = t.icon;
              return (
                <Button
                  key={t.id}
                  type="button"
                  size="sm"
                  variant={kind === t.id ? "default" : "outline"}
                  onClick={() => {
                    setKind(t.id);
                    setResults([]);
                  }}
                  data-testid={`identify-kind-${t.id}`}
                >
                  <Icon className="h-3.5 w-3.5" /> {t.label}
                </Button>
              );
            })}
            {kind === "tv" && (
              <div className="flex items-center gap-1.5 ml-auto text-xs">
                <span>S</span>
                <Input
                  className="w-14 h-8"
                  value={season}
                  onChange={(e) => setSeason(e.target.value)}
                />
                <span>E</span>
                <Input
                  className="w-14 h-8"
                  value={episode}
                  onChange={(e) => setEpisode(e.target.value)}
                />
              </div>
            )}
          </div>
          <div className="flex gap-2">
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={placeholderByKind[kind]}
              data-testid="identify-search-input"
            />
            <Button type="submit" disabled={loading} data-testid="identify-search-btn">
              <Search className="h-4 w-4" />
              {loading ? "Searching..." : "Search"}
            </Button>
          </div>
          {error && <p className="text-xs text-amber-400">{error}</p>}
        </form>

        <div className="flex-1 overflow-y-auto p-4 space-y-2">
          {sourceObjectId && onApplySuggestion && (
            <FingerprintSuggestions sourceObjectId={sourceObjectId} onApply={onApplySuggestion} />
          )}
          {results.map((cand) => (
            <button
              key={`${cand.provider}:${cand.external_id}`}
              type="button"
              onClick={() =>
                onSelect({
                  ...cand,
                  item_kind: resolvedItemKind(),
                  season_number: kind === "tv" ? Number(season) || 1 : null,
                  episode_number: kind === "tv" ? Number(episode) || 1 : null,
                })
              }
              data-testid={`identify-result-${cand.external_id}`}
              className="w-full text-left flex gap-3 rounded-lg border border-border bg-card p-3 hover:border-primary/70 hover:bg-accent/50 transition-colors"
            >
              <div className="h-24 w-16 shrink-0 rounded bg-zinc-900 overflow-hidden flex items-center justify-center">
                {cand.poster_url ? (
                  <img
                    src={cand.poster_url}
                    alt={cand.title}
                    className="h-full w-full object-cover"
                  />
                ) : kind === "ebook" ? (
                  <BookOpen className="h-6 w-6 text-zinc-600" />
                ) : kind === "track" ? (
                  <Music className="h-6 w-6 text-zinc-600" />
                ) : (
                  <Film className="h-6 w-6 text-zinc-600" />
                )}
              </div>
              <div className="flex-1 min-w-0 space-y-1">
                <div className="flex items-center gap-2">
                  <span className="font-semibold text-sm truncate">{cand.title}</span>
                  {cand.year && <Badge variant="secondary">{cand.year}</Badge>}
                  <Badge variant="outline">{cand.provider.toUpperCase()}</Badge>
                </div>
                {cand.overview && <p className="text-xs text-muted-foreground line-clamp-3">{cand.overview}</p>}
              </div>
            </button>
          ))}
        </div>
      </Card>
    </div>
  );
}

function FingerprintSuggestions({
  sourceObjectId,
  onApply,
}: {
  sourceObjectId: string;
  onApply: (suggestion: IdentifySuggestionDto) => Promise<void> | void;
}) {
  const q = useQuery({
    queryKey: ["identify-suggestions", sourceObjectId],
    queryFn: () => prismClient.getIdentifySuggestions(sourceObjectId),
    // Keep polling while a fingerprint / keyframe job is still running for this file.
    refetchInterval: (query) => (query.state.data?.analysis_pending ? 1500 : false),
  });
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const data = q.data;
  if (!data || (data.suggestions.length === 0 && !data.analysis_pending)) return null;
  return (
    <div className="space-y-2 pb-2 border-b border-border" data-testid="identify-suggestions">
      <div className="flex items-center gap-2 text-xs font-medium text-emerald-300">
        <Fingerprint className="h-3.5 w-3.5" /> Fingerprint matches
        {data.analysis_pending && <span className="text-muted-foreground font-normal">analyzing…</span>}
      </div>
      {data.suggestions.map((s) => (
        <button
          key={s.id}
          type="button"
          disabled={busy !== null}
          onClick={async () => {
            setBusy(s.id);
            setError(null);
            try {
              await onApply(s);
            } catch (err) {
              setError(err instanceof Error ? err.message : "Could not apply the suggestion");
            } finally {
              setBusy(null);
            }
          }}
          data-testid={`identify-suggestion-${s.external_id}`}
          data-confidence={s.confidence.toFixed(2)}
          className="w-full text-left flex items-center gap-3 rounded-lg border border-emerald-900/60 bg-emerald-950/20 p-3 hover:border-emerald-500/70 transition-colors"
        >
          <div className="flex-1 min-w-0 space-y-0.5">
            <div className="flex items-center gap-2">
              <span className="font-semibold text-sm truncate">{s.title}</span>
              {s.year && <Badge variant="secondary">{s.year}</Badge>}
              <Badge variant="outline">{s.provider === "acoustid" ? "AcoustID" : "Keyframes"}</Badge>
            </div>
            {s.detail && <p className="text-xs text-muted-foreground truncate">{s.detail}</p>}
            <p className="text-[11px] text-muted-foreground">{s.evidence}</p>
          </div>
          <span className="text-sm font-semibold text-emerald-300">{Math.round(s.confidence * 100)}%</span>
        </button>
      ))}
      {error && <p className="text-xs text-red-400">{error}</p>}
    </div>
  );
}
