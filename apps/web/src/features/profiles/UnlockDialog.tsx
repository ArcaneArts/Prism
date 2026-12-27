import { useState } from "react";
import { Button, Dialog, Input } from "@prism/ui";
import type { UnlockTarget } from "./shared";

/** Remounted per target (keyed by the caller), so the secret never carries over. Asks for the target profile's PIN, or the account password when leaving a restricted profile. */
export function UnlockDialog({
  target,
  mainName,
  busy,
  error,
  onChangeMethod,
  onSubmit,
  onClose,
}: {
  target: UnlockTarget | null;
  mainName: string;
  busy: boolean;
  error: string | null;
  onChangeMethod: () => void;
  onSubmit: (secret: string) => void;
  onClose: () => void;
}) {
  const [secret, setSecret] = useState("");
  const pin = target?.needs === "pin";
  return (
    <Dialog
      open={target !== null}
      onClose={onClose}
      size="sm"
      title={`Switch to ${target?.profile?.name ?? mainName}`}
      error={error}
      errorTestId="profile-switch-error"
      data-testid="profile-unlock-dialog"
      onSubmit={() => {
        if (target) onSubmit(secret);
      }}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={busy || !secret} data-testid="profile-unlock-submit">
            Switch
          </Button>
        </>
      }
    >
      <Input
        type="password"
        inputMode={pin ? "numeric" : undefined}
        aria-label={pin ? "Profile PIN" : "Account password"}
        placeholder={pin ? "PIN" : "Account password"}
        value={secret}
        onChange={(e) => setSecret(e.target.value)}
        data-testid={pin ? "profile-pin-input" : "profile-password-input"}
      />
      {target?.profile?.has_pin && (
        <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={onChangeMethod}>
          {pin ? "Use account password" : "Use profile PIN"}
        </Button>
      )}
    </Dialog>
  );
}
