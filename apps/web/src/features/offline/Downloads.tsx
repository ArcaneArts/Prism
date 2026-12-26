import { useEffect, useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { ArtPlaceholder, List, ListRow, cn } from "@prism/ui";
import { listDownloads, type Download } from "../../lib/downloads";
import { formatBytes } from "../../lib/format";
import { queryKeys } from "../../lib/queries";
import { resumeAtMs } from "../../lib/resume";
import { playAll } from "../listen/audio";

export function useDownloads() {
  return useQuery({
    queryKey: queryKeys.downloads(),
    queryFn: listDownloads,
    // Read from this device, so it has to work without a connection.
    networkMode: "always",
  });
}

export interface OpenDownload {
  onPlayVideo: (video: { id: string; title: string; startPositionMs: number }) => void;
  onOpenBook: (book: MediaItemSummaryDto) => void;
}

const TABS = [
  { tab: "watch", label: "Watch" },
  { tab: "listen", label: "Listen" },
  { tab: "read", label: "Read" },
] as const;

function place(summary: MediaItemSummaryDto): string | null {
  const { progress } = summary;
  if (!progress || (!progress.completed && progress.percent_complete <= 0) || summary.item_kind === "track") return null;
  return progress.completed ? "Finished" : `${Math.max(1, Math.round(progress.percent_complete * 100))}%`;
}

function Cover({ cover, title, square }: { cover: Download["cover"]; title: string; square: boolean }) {
  const url = useMemo(() => {
    if (!cover) return undefined;
    const image = cover instanceof Blob ? cover : new Blob([cover.bytes], { type: cover.type });
    return URL.createObjectURL(image);
  }, [cover]);
  useEffect(() => () => { if (url) URL.revokeObjectURL(url); }, [url]);
  return (
    <div className={cn("w-10 shrink-0 overflow-hidden rounded", square ? "h-10" : "h-14")}>
      {url ? <img src={url} alt="" className="size-full object-cover" /> : <ArtPlaceholder seed={title} />}
    </div>
  );
}

/** The titles on this device, which play without the worker: under one `title`, or by where they belong. */
export function DownloadList({ downloads, title, onPlayVideo, onOpenBook }: OpenDownload & { downloads: Download[]; title?: string }) {
  const open = (summary: MediaItemSummaryDto) => {
    if (summary.client_tab === "watch") {
      onPlayVideo({ id: summary.id, title: summary.title, startPositionMs: resumeAtMs(summary) });
    } else if (summary.client_tab === "read") {
      onOpenBook(summary);
    } else {
      const songs = downloads.map(({ detail }) => detail.summary).filter((other) => other.item_kind === "track");
      if (summary.item_kind === "track") playAll(songs, songs.indexOf(summary));
      else playAll([summary]);
    }
  };
  const groups = title
    ? [{ label: title, titles: downloads }]
    : TABS.map(({ tab, label }) => ({ label, titles: downloads.filter(({ detail }) => detail.summary.client_tab === tab) }));
  return (
    <div className="space-y-6" data-testid="downloads">
      {groups.map(({ label, titles }) => {
        if (titles.length === 0) return null;
        return (
          <List key={label} title={label}>
            {titles.map(({ itemId, detail: { summary }, subtitle, files, cover }) => (
              <ListRow
                key={itemId}
                leading={<Cover cover={cover} title={summary.title} square={summary.client_tab === "listen"} />}
                title={<span className="truncate">{summary.title}</span>}
                detail={[
                  subtitle ?? summary.subtitle ?? summary.author_or_artist,
                  place(summary),
                  formatBytes(files.reduce((total, file) => total + file.bytes, 0)),
                ].filter(Boolean).join(" · ")}
                onClick={() => open(summary)}
                data-testid={`download-${summary.title}`}
              />
            ))}
          </List>
        );
      })}
    </div>
  );
}
