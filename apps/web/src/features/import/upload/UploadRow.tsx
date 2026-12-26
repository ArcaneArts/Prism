import { CheckCircle2, Search, ShieldCheck, Trash2 } from "lucide-react";
import { Badge, Button, Checkbox, IconButton, ListRow } from "@prism/ui";
import { CoverThumb } from "../CoverThumb";
import { formatBytes } from "../../../lib/format";
import type { StagedFile } from "./useUploadQueue";

const declineLabel = { reserve: "Remove", send: "Cancel", finish: "Cancel", cancel: "Dismiss", published: "Dismiss" };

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
  const { state } = item;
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
          <span className="whitespace-normal [overflow-wrap:anywhere]">
            {item.relativePath} · {formatBytes(item.file.size)}
          </span>
          {"message" in state && (
            <span role="alert" className="block whitespace-normal break-words text-warn">
              {state.message}
              {state.status === "error" && state.stage === "cancel" && " Dismiss leaves cleanup to the worker after expiry."}
            </span>
          )}
        </>
      }
      trailing={
        <>
          {state.status === "probing" && <Badge variant="secondary">Identifying…</Badge>}
          {state.status === "identified" && (
            <Badge variant="success">
              <CheckCircle2 className="mr-1 h-3 w-3" /> Ready
            </Badge>
          )}
          {state.status === "unidentified" && (
            <>
              <Badge variant="warning" className="text-foreground">Unidentified</Badge>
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
          {state.status === "queued" && <Badge variant="secondary">Queued</Badge>}
          {state.status === "uploading" && <Badge variant="default">Uploading {state.progressPct}%</Badge>}
          {state.status === "waiting" && <Badge variant="secondary">Waiting for connection</Badge>}
          {"cancel" in state && (
            <Button size="sm" variant="ghost" onClick={state.cancel}>
              {"stage" in state ? declineLabel[state.stage] : "Cancel"}
            </Button>
          )}
          {state.status === "cancelling" && <Badge variant="secondary">Cancelling…</Badge>}
          {state.status === "finishing" && <Badge variant="secondary">Finishing…</Badge>}
          {state.status === "done" && (
            <Badge variant="success" data-testid={`import-done-${name}`}>
              Uploaded
            </Badge>
          )}
          {state.status === "error" && (
            <>
              <Button size="sm" onClick={state.retry}>{state.stage === "cancel" ? "Retry cancellation" : "Retry"}</Button>
              <Button size="sm" variant="ghost" onClick={state.decline}>{declineLabel[state.stage]}</Button>
            </>
          )}
          {!("cancel" in state) && !["error", "cancelling", "finishing"].includes(state.status) && (
            <IconButton icon={Trash2} label="Remove" variant="ghost" onClick={onRemove} />
          )}
        </>
      }
    />
  );
}
