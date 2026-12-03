import { useState } from "react";
import { Search, X, Film, Tv } from "lucide-react";
import type { IdentifyCandidateDto } from "@prism/api-client";
import { Badge, Button, Card, Input } from "@prism/ui";
import { prismClient } from "../lib/store";

interface IdentifyModalProps {
  filename: string;
  initialQuery?: string;
  initialKind?: "movie" | "tv";
  onSelect: (candidate: IdentifyCandidateDto) => void;
  onClose: () => void;
}

export function IdentifyModal({
  filename,
  initialQuery = "",
  initialKind = "movie",
  onSelect,
  onClose,
}: IdentifyModalProps) {
  const [kind, setKind] = useState<"movie" | "tv">(initialKind);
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

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-sm">
      <Card className="w-full max-w-2xl max-h-[85vh] flex flex-col overflow-hidden border-zinc-800 bg-zinc-950">
        <div className="flex items-center justify-between border-b border-border p-4">
          <div>
            <h2 className="text-base font-semibold">Identify Media</h2>
            <p className="text-xs text-muted-foreground truncate max-w-lg">{filename}</p>
          </div>
          <Button variant="ghost" size="icon" onClick={onClose}>
            <X className="h-4 w-4" />
          </Button>
        </div>

        <form onSubmit={handleSearch} className="p-4 border-b border-border space-y-3">
          <div className="flex gap-2">
            <Button
              type="button"
              size="sm"
              variant={kind === "movie" ? "default" : "outline"}
              onClick={() => setKind("movie")}
            >
              <Film className="h-3.5 w-3.5" /> Movie
            </Button>
            <Button
              type="button"
              size="sm"
              variant={kind === "tv" ? "default" : "outline"}
              onClick={() => setKind("tv")}
            >
              <Tv className="h-3.5 w-3.5" /> TV Show
            </Button>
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
              placeholder="Search TMDB by title..."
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
          {results.map((cand) => (
            <button
              key={`${cand.provider}:${cand.external_id}`}
              type="button"
              onClick={() =>
                onSelect({
                  ...cand,
                  item_kind: kind === "tv" ? "episode" : "movie",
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
                <p className="text-xs text-muted-foreground line-clamp-3">
                  {cand.overview || "No description available."}
                </p>
              </div>
            </button>
          ))}
        </div>
      </Card>
    </div>
  );
}
