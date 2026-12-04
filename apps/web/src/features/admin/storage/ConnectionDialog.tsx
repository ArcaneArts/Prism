import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Dialog, Field, Input, toast } from "@prism/ui";
import { queryKeys } from "../../../lib/queries";
import { prismClient } from "../../../lib/store";
import { DialogFooter, useSubmit } from "../shared";

export function ConnectionDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [region, setRegion] = useState("us-east-1");
  const [bucket, setBucket] = useState("");
  const [access, setAccess] = useState("");
  const [secret, setSecret] = useState("");
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.createStorageConnection({
      name: name.trim() || bucket.trim(),
      endpoint_url: endpoint.trim() || null,
      region: region.trim() || "us-east-1",
      bucket: bucket.trim(),
      access_key_id: access.trim(),
      secret_access_key: secret,
      path_style: true,
      presign_public_endpoint_url: null,
    });
    await qc.invalidateQueries({ queryKey: queryKeys.admin.connections() });
    toast("Connection added");
    onClose();
  });
  return (
    <Dialog open onClose={onClose} title="Add S3 connection" onSubmit={submit} error={error} footer={<DialogFooter onClose={onClose} busy={busy} label="Add" />}>
      <div className="grid grid-cols-2 gap-3">
        <Field label="Bucket">
          <Input value={bucket} onChange={(e) => setBucket(e.target.value)} required />
        </Field>
        <Field label="Region">
          <Input value={region} onChange={(e) => setRegion(e.target.value)} />
        </Field>
      </div>
      <Field label="Endpoint URL" hint="Leave empty for AWS">
        <Input placeholder="http://127.0.0.1:9000" value={endpoint} onChange={(e) => setEndpoint(e.target.value)} />
      </Field>
      <div className="grid grid-cols-2 gap-3">
        <Field label="Access key">
          <Input value={access} onChange={(e) => setAccess(e.target.value)} required autoComplete="off" />
        </Field>
        <Field label="Secret key">
          <Input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} required autoComplete="off" />
        </Field>
      </div>
      <Field label="Name">
        <Input placeholder={bucket || "My bucket"} value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
    </Dialog>
  );
}
