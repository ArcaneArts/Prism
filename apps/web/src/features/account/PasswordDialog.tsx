import { useState } from "react";
import { Button, Dialog, Field, Input } from "@prism/ui";
import { useSubmit } from "../admin/shared";

const MIN = 8;

/**
 * `change`: your own password, which needs the current one and signs out your other devices.
 * `reset`: an admin setting someone's password, which signs them out everywhere.
 */
export function PasswordDialog({
  mode,
  name,
  save,
  onClose,
}: {
  mode: "change" | "reset";
  /** Whose password, for the reset note. */
  name?: string;
  save: (current: string, next: string) => Promise<unknown>;
  onClose: () => void;
}) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const { busy, error, submit } = useSubmit(async () => {
    await save(current, next);
    onClose();
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={mode === "change" ? "Change password" : `New password for ${name}`}
      onSubmit={submit}
      error={error}
      errorTestId="password-error"
      data-testid="password-dialog"
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy || next.length < MIN || (mode === "change" && !current)} data-testid="password-save">
            {busy ? "Saving…" : "Save"}
          </Button>
        </>
      }
    >
      {mode === "change" && (
        <Field label="Current password">
          <Input type="password" value={current} onChange={(e) => setCurrent(e.target.value)} autoComplete="current-password" data-testid="password-current" />
        </Field>
      )}
      <Field label="New password" hint={`At least ${MIN} characters`}>
        <Input type="password" value={next} onChange={(e) => setNext(e.target.value)} autoComplete="new-password" minLength={MIN} data-testid="password-new" />
      </Field>
      <p className="text-sm text-muted-foreground">
        {mode === "change" ? "Your other devices will be signed out." : `${name} will be signed out everywhere.`}
      </p>
    </Dialog>
  );
}
