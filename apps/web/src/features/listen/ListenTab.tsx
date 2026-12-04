import { useState } from "react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { Button } from "@prism/ui";
import { useListenHome } from "../../lib/queries";
import { LibraryFilter } from "../../components/LibraryFilter";
import { PlaylistsView } from "../../components/PlaylistsView";
import { AlbumDialog } from "./AlbumDialog";
import { AudiobookDialog } from "./AudiobookDialog";
import { AudiobooksSection, ContinueListening, PodcastsSection, QueueSection } from "./LibrarySections";
import { MusicSection } from "./MusicSection";
import { StatsView } from "./StatsView";

interface ListenTabProps {
  section: string;
  /** Absent on sub-profiles, which have no Import mode. */
  onGoPending?: () => void;
}

const LIBRARY_SECTIONS = new Set(["music", "audiobooks", "podcasts"]);

export function ListenTab({ section, onGoPending }: ListenTabProps) {
  const [libraryId, setLibraryId] = useState<string | undefined>(undefined);
  const [album, setAlbum] = useState<MediaItemSummaryDto | null>(null);
  const [audiobook, setAudiobook] = useState<MediaItemSummaryDto | null>(null);
  const home = useListenHome(libraryId ?? null).data;
  const isLibrary = LIBRARY_SECTIONS.has(section);

  return (
    <div className="space-y-8 pb-24" data-testid="listen-tab">
      {isLibrary && (
        <div className="flex flex-wrap items-center gap-2">
          <LibraryFilter value={libraryId} onChange={setLibraryId} />
          {onGoPending && home && home.pending_count > 0 && (
            <Button size="sm" variant="secondary" onClick={onGoPending}>
              {home.pending_count} pending
            </Button>
          )}
        </div>
      )}

      {isLibrary && home && <ContinueListening items={home.continue_listening} />}
      {section === "music" && home && <MusicSection home={home} onOpenAlbum={setAlbum} />}
      {section === "audiobooks" && home && <AudiobooksSection home={home} onOpen={setAudiobook} />}
      {section === "podcasts" && home && <PodcastsSection home={home} />}
      {section === "queue" && <QueueSection />}
      {section === "playlists" && <PlaylistsView />}
      {section === "stats" && <StatsView />}

      {album && <AlbumDialog album={album} onClose={() => setAlbum(null)} />}
      {audiobook && <AudiobookDialog book={audiobook} onClose={() => setAudiobook(null)} />}
    </div>
  );
}
