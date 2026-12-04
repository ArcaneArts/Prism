import { useQuery } from "@tanstack/react-query";
import { Button } from "@prism/ui";
import { prismClient } from "../lib/store";

/** Library chips; hidden when there is only one library to pick from. */
export function LibraryFilter({ value, onChange }: { value: string | undefined; onChange: (id: string | undefined) => void }) {
  const libsQuery = useQuery({ queryKey: ["libraries"], queryFn: () => prismClient.getLibraries() });
  const libs = libsQuery.data ?? [];
  if (libs.length < 2) return null;
  return (
    <div className="flex max-w-full items-center gap-1.5 overflow-x-auto">
      <Button size="sm" variant={!value ? "secondary" : "ghost"} onClick={() => onChange(undefined)}>
        All
      </Button>
      {libs.map((lib) => (
        <Button
          key={lib.id}
          size="sm"
          variant={value === lib.id ? "secondary" : "ghost"}
          onClick={() => onChange(lib.id)}
          className="shrink-0"
        >
          {lib.name}
        </Button>
      ))}
    </div>
  );
}
