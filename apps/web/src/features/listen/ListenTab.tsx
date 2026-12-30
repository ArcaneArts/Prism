import { useState } from "react";
import { BarChart3 } from "lucide-react";
import { ActionButton, Dialog, PageActions } from "@prism/ui";
import { useListenHome } from "../../lib/queries";
import { navigateTo } from "../../lib/navigation";
import { openArtist, openGenre, openTitle } from "../../lib/detailStore";
import { LibraryFilter, listenLibraryScope, useLibraryFilter } from "../../components/LibraryFilter";
import { PlaylistsView } from "./playlists";
import { BrowseView, type BrowseCategory } from "./browse";
import { QueueSection } from "./LibrarySections";
import { StatsView } from "./StatsView";

interface ListenTabProps {
  section: string;
}

/** Listen: Browse (`music`), Playlists and Queue. */
export function ListenTab({ section }: ListenTabProps) {
  const [category, setCategory] = useState<BrowseCategory | null>(null);
  const [stats, setStats] = useState(false);
  // A playlist picked on the Browse shelf, opened once Playlists shows.
  const [openPlaylist, setOpenPlaylist] = useState<string | null>(null);
  const library = useLibraryFilter(listenLibraryScope(section, category));
  const lib = library.value ?? null;
  const home = useListenHome(lib).data;
  const browsing = section === "music";

  return (
    <div className="space-y-8 pb-24" data-testid="listen-tab">
      {browsing && (
        <>
          <PageActions>
            <ActionButton icon={BarChart3} label="Stats" variant="outline" onClick={() => setStats(true)} data-testid="listen-stats-open" />
          </PageActions>
          <LibraryFilter {...library} />
          {home && (
            <BrowseView
              home={home}
              libraryId={lib}
              category={category}
              onCategory={setCategory}
              onOpenAlbum={openTitle}
              onOpenArtist={(a) => openArtist(a.name, lib, a)}
              onOpenAudiobook={openTitle}
              onOpenGenre={(g) => openGenre(g, lib)}
              onOpenPlaylist={(id) => {
                setOpenPlaylist(id);
                navigateTo("listen", "playlists");
              }}
            />
          )}
        </>
      )}
      {section === "queue" && <QueueSection />}
      {section === "playlists" && <PlaylistsView openId={openPlaylist} onOpened={() => setOpenPlaylist(null)} />}

      {stats && (
        <Dialog open size="lg" onClose={() => setStats(false)} title="Listening stats" data-testid="listen-stats-dialog">
          <StatsView />
        </Dialog>
      )}
    </div>
  );
}
