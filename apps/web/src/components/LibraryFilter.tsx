import { useState } from "react";
import type { LibraryBrowseScope, LibraryDto } from "@prism/api-client";
import { Select } from "@prism/ui";
import type { BrowseCategory } from "../features/listen/browse";
import { useBrowseLibraries } from "../lib/queries";

export function watchLibraryScope(section: string): LibraryBrowseScope | null {
  switch (section) {
    case "home": return "watch";
    case "movies":
    case "shows": return section;
    case "podcasts": return "video_podcasts";
    default: return null;
  }
}

export function listenLibraryScope(section: string, category: BrowseCategory | null): LibraryBrowseScope | null {
  if (section !== "music") return null;
  switch (category) {
    case null: return "listen";
    case "audiobooks": return "audiobooks";
    case "podcasts": return "audio_podcasts";
    case "albums":
    case "artists":
    case "genres":
    case "songs": return "music";
  }
}

type LibraryChoice = Pick<LibraryDto, "id" | "name">;

/** Only a choice the viewer can see and change may narrow the catalog. */
export function useLibraryFilter(scope: LibraryBrowseScope | null) {
  const [selected, setSelected] = useState<string>();
  const { data } = useBrowseLibraries(scope);
  const libraries = data && data.length >= 2 ? data : [];
  const value = libraries.some((library) => library.id === selected) ? selected : undefined;
  // While a new scope loads, suspend the filter. Discard it once membership rules it out.
  if (data && selected !== value) setSelected(undefined);
  return { libraries, value, onChange: setSelected };
}

export function LibraryFilter({ libraries, value, onChange }: {
  libraries: LibraryChoice[];
  value: string | undefined;
  onChange: (id: string | undefined) => void;
}) {
  if (!libraries.length) return null;
  return (
    <label className="flex w-fit max-w-full items-center gap-2">
      <span className="text-xs font-medium text-muted-foreground">Library</span>
      <Select
        compact
        className="w-auto min-w-0 max-w-64 [&>select]:min-w-0 [&>select]:truncate"
        value={value ?? ""}
        onChange={(event) => onChange(event.currentTarget.value || undefined)}
      >
        <option value="">All libraries</option>
        {libraries.map((library) => (
          <option key={library.id} value={library.id}>{library.name}</option>
        ))}
      </Select>
    </label>
  );
}
