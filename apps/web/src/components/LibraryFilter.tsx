import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import type { LucideIcon } from "lucide-react";
import { Button, Card } from "@prism/ui";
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

export function EmptyState({
  icon: Icon,
  title,
  children,
  testid,
}: {
  icon: LucideIcon;
  title: string;
  children?: ReactNode;
  testid?: string;
}) {
  return (
    <Card className="p-10 text-center space-y-2" data-testid={testid}>
      <Icon className="h-10 w-10 mx-auto text-muted-foreground" />
      <h3 className="text-base font-semibold">{title}</h3>
      {children}
    </Card>
  );
}
