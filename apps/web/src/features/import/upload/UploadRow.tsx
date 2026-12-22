import { CheckCircle2, Search, ShieldCheck, Trash2 } from "lucide-react";
import { Badge, Button, Checkbox, IconButton, ListRow } from "@prism/ui";
import { CoverThumb } from "../CoverThumb";
import { formatBytes } from "../../../lib/format";
import type { StagedFile } from "./useUploadQueue";

/** A file in the upload queue, with its poster once it is identified. */
export function UploadRow({
  item,
  onIdentify,
  onAllow,
  onRemove,
}: {
  item: StagedFile;
  onIdentify: () => void;
  onAllow: (allow: boolean) => void;
  onRemove: () => void;
}) {
  const name = item.file.name;
  return (
    <ListRow
      data-testid={`import-row-${name}`}
      leading={<CoverThumb url={item.match?.poster_url} icon={ShieldCheck} />}
      title={
        <span className="truncate">
          {item.match ? `${item.match.title}${item.match.year ? ` (${item.match.year})` : ""}` : name}
        </span>
      }
      detail={
        <>
          {item.relativePath} · {formatBytes(item.file.size)}
          {item.error && <span className="block text-red-400">{item.error}</span>}
        </>
      }
      trailing={
        <>
          {item.status === "probing" && <Badge variant="secondary">Identifying…</Badge>}
          {item.status === "identified" && (
            <Badge variant="success">
              <CheckCircle2 className="mr-1 h-3 w-3" /> Ready
            </Badge>
          )}
          {item.status === "unidentified" && (
            <>
              <Badge variant="warning">Unidentified</Badge>
              <Button size="sm" onClick={onIdentify} data-testid={`import-resolve-${name}`}>
                <Search className="h-3.5 w-3.5" /> Identify
              </Button>
              <Checkbox
                className="text-xs text-muted-foreground"
                label="Upload anyway"
                checked={item.allowUnidentified}
                onChange={(e) => onAllow(e.target.checked)}
              />
            </>
          )}
          {item.status === "queued" && <Badge variant="secondary">Queued</Badge>}
          {item.status === "uploading" && <Badge variant="default">Uploading {item.progressPct}%</Badge>}
          {item.status === "done" && (
            <Badge variant="success" data-testid={`import-done-${name}`}>
              Uploaded
            </Badge>
          )}
          {item.status === "error" && <Badge variant="warning">Failed</Badge>}
          {item.status !== "uploading" && <IconButton icon={Trash2} label="Remove" variant="ghost" onClick={onRemove} />}
        </>
      }
    />
  );
}
