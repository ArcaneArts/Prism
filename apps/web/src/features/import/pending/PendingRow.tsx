import { BookOpen, Check, File, FileAudio, FileVideo, Play, Search } from "lucide-react";
import type { PendingObjectDto } from "@prism/api-client";
import { Badge, Button, ListRow } from "@prism/ui";
import { formatBytes } from "../../../lib/format";

const KIND_ICON = { video: FileVideo, audio: FileAudio, ebook: BookOpen } as const;
const IDENTIFIABLE = new Set(["video", "audio", "ebook"]);

/** One file waiting for review: what ingest made of it, and its best suggestion one click away. */
export function PendingRow({
  obj,
  accepting,
  onAccept,
  onIdentify,
  onPlay,
}: {
  obj: PendingObjectDto;
  accepting: boolean;
  onAccept: () => void;
  onIdentify: () => void;
  onPlay: () => void;
}) {
  const guess = obj.guess_title
    ? obj.guess_artist
      ? `${obj.guess_title} · ${obj.guess_artist}`
      : obj.guess_title
    : obj.filename;
  const top = obj.top_suggestion;
  const icon = KIND_ICON[obj.detected_kind as keyof typeof KIND_ICON] ?? File;
  const needsAttention = obj.processing_state === "uncategorized" || obj.processing_state === "failed";

  return (
    <ListRow
      icon={icon}
      title={<span className="truncate">{guess}</span>}
      detail={`${obj.relative_path} · ${formatBytes(obj.size_bytes)}`}
      data-testid={`pending-row-${obj.filename}`}
      trailing={
        <>
          {needsAttention && <Badge variant="warning">{obj.processing_state}</Badge>}
          {obj.processing_state !== "ready" && !needsAttention && (
            <Badge variant="secondary">{obj.processing_state}</Badge>
          )}
          {top && (
            <Button
              size="sm"
              variant="secondary"
              disabled={accepting}
              title={[top.detail, top.evidence].filter(Boolean).join(" · ")}
              onClick={onAccept}
              className="max-w-[16rem]"
              data-testid={`pending-accept-${obj.filename}`}
            >
              <Check className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{top.title}</span>
              <span
                className="shrink-0 text-xs tabular-nums text-muted-foreground"
                data-testid={`pending-suggestions-${obj.filename}`}
              >
                {Math.round(top.confidence * 100)}%
              </span>
            </Button>
          )}
          {obj.item_id && obj.detected_kind === "video" && (
            <Button size="sm" variant="secondary" onClick={onPlay} data-testid={`pending-play-${obj.filename}`}>
              <Play className="h-3.5 w-3.5 fill-current" /> Play
            </Button>
          )}
          {obj.item_id && IDENTIFIABLE.has(obj.detected_kind) && (
            <Button size="sm" onClick={onIdentify} data-testid={`pending-identify-${obj.filename}`}>
              <Search className="h-3.5 w-3.5" /> Identify
            </Button>
          )}
        </>
      }
    />
  );
}
