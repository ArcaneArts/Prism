import { useState } from "react";
import type { LucideIcon } from "lucide-react";
import { ArtworkImage } from "@prism/ui";

/** A 40×56 cover beside a list tile's text; the tinted placeholder when there is none or it fails. */
export function CoverThumb({ url, icon: Icon }: { url?: string | null; icon: LucideIcon }) {
  const [failed, setFailed] = useState<string | null>(null);
  if (url && failed !== url) {
    return <ArtworkImage src={url} alt="" onError={() => setFailed(url)} className="h-14 w-10 shrink-0 rounded-md object-cover" />;
  }
  return (
    <div className="grid h-14 w-10 shrink-0 place-items-center rounded-md bg-tint-950 text-tint-300">
      <Icon className="h-[18px] w-[18px]" />
    </div>
  );
}
