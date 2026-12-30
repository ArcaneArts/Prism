import { CloudOff } from "lucide-react";
import { PrismApiError } from "@prism/api-client";
import { Button, EmptyState } from "@prism/ui";

function explanation(error: Error) {
  if (error.name === "TimeoutError") return "The server took too long to respond.";
  if (error instanceof PrismApiError) return `The server returned HTTP ${error.status}.`;
  return "Check your connection to the Prism server.";
}

export function CatalogError({ title, error, retry }: {
  title: string;
  error: Error;
  retry: () => void;
}) {
  return (
    <EmptyState
      icon={CloudOff}
      title={title}
      action={
        <Button size="sm" variant="secondary" onClick={retry} data-testid="catalog-retry">
          Try again
        </Button>
      }
    >
      <span role="alert">{explanation(error)}</span>
    </EmptyState>
  );
}
