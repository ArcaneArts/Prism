import { useState } from "react";
import { Cloud } from "lucide-react";
import type { StorageConnectionDto } from "@prism/api-client";
import { Badge, Button, Dialog, Field, List, ListRow, errorText, toast } from "@prism/ui";
import { prismClient } from "../../../lib/store";

interface CorsResult {
  name: string;
  message: string;
  ok: boolean;
  json: string;
}

export function ConnectionsList({ conns }: { conns?: StorageConnectionDto[] }) {
  const [cors, setCors] = useState<CorsResult | null>(null);
  if (!conns || conns.length === 0) return null;

  async function test(c: StorageConnectionDto) {
    try {
      const res = await prismClient.testStorageConnection(c.id);
      setCors({ name: c.name, message: res.message, ok: res.ok, json: JSON.stringify(res.recommended_cors_json, null, 2) });
    } catch (err) {
      toast(errorText(err), "error");
    }
  }

  return (
    <>
      <List title="S3 connections">
        {conns.map((c) => (
          <ListRow
            key={c.id}
            icon={Cloud}
            title={c.name}
            detail={`${c.bucket} · ${c.endpoint_url ?? c.region}`}
            trailing={
              <Button size="sm" variant="outline" onClick={() => void test(c)}>
                Test
              </Button>
            }
          />
        ))}
      </List>
      <Dialog
        open={cors !== null}
        onClose={() => setCors(null)}
        title={cors?.name ?? ""}
        footer={
          <Button size="sm" onClick={() => setCors(null)}>
            Done
          </Button>
        }
      >
        <Badge variant={cors?.ok ? "success" : "warning"}>{cors?.message}</Badge>
        <Field label="Recommended bucket CORS">
          <pre className="max-h-64 overflow-auto rounded-md bg-zinc-950 p-3 text-[11px]">{cors?.json}</pre>
        </Field>
      </Dialog>
    </>
  );
}
