import { useLayoutEffect, useRef, useState } from "react";
import { Button, Dialog, Input, toast } from "@prism/ui";
import { prismClient } from "../../lib/store";
import type { UnlockTarget } from "./shared";

/** Remounted per target (keyed by the caller), so the secret never carries over. Asks for the target profile's PIN, or the account password when leaving a restricted profile. */
export function UnlockDialog({
  loginId,
  target,
  mainName,
  busy,
  error,
  onChangeMethod,
  onSubmit,
  onClose,
}: {
  loginId: string | undefined;
  target: UnlockTarget | null;
  mainName: string;
  busy: boolean;
  error: string | null;
  onChangeMethod: () => void;
  onSubmit: (secret: string, onPinAccepted?: () => void) => void;
  onClose: () => void;
}) {
  const [secret, setSecret] = useState("");
  const pin = target?.needs === "pin";
  const pins = window.__PRISM_PLATFORM__?.profilePins;
  // loginId is random for each sign-in and stable across token refreshes.
  const key = pin && target.profile && loginId ? `${loginId}/${target.profile.id}` : null;
  const [status, setStatus] = useState<{ available: boolean; saved: boolean } | null>(null);
  const [remember, setRemember] = useState(false);
  const [prompting, setPrompting] = useState(false);
  const [pinError, setPinError] = useState<string | null>(null);
  // A native prompt may finish after Cancel, a second dialog or a switch in another tab.
  const current = useRef<AbortSignal | null>(null);
  useLayoutEffect(() => {
    if (!pins || !key) return;
    const scope = current.current = prismClient.profileSignal;
    void pins.status(key).then((state) => {
      if (current.current === scope && !scope.aborted) setStatus(state);
    }).catch(() => {}); // Older mobile shells still have manual entry.
    return () => { current.current = null; };
  }, [pins, key]);

  const close = () => {
    current.current = null;
    onClose();
  };

  const savedPin = async (action: "read" | "forget") => {
    const scope = current.current;
    if (!pins || !key || !scope || scope.aborted) return;
    setPrompting(true);
    setPinError(null);
    try {
      if (action === "read") {
        const value = await pins.read(key);
        if (current.current === scope && !scope.aborted && value) onSubmit(value);
      } else {
        await pins.forget(key);
        setStatus((state) => state && { ...state, saved: false });
      }
    } catch {
      setPinError(action === "read"
        ? "Enter your PIN or use your account password."
        : "Couldn't remove the saved PIN. Try again.");
    } finally {
      setPrompting(false);
    }
  };
  const pending = busy || prompting;
  return (
    <Dialog
      open={target !== null}
      onClose={close}
      size="sm"
      title={`Switch to ${target?.profile?.name ?? mainName}`}
      error={pinError ?? error}
      errorTestId="profile-switch-error"
      data-testid="profile-unlock-dialog"
      onSubmit={() => {
        if (!target || pending || !secret) return;
        setPinError(null);
        const login = prismClient.sessionSignal;
        onSubmit(secret, pins && key && remember ? () => {
          if (login.aborted || !current.current) return;
          void pins.save(key, secret).catch(() => {
            if (!login.aborted) toast("Profile switched. Couldn't save the PIN on this device.", "error");
          });
        } : undefined);
      }}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={close}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={pending || !secret} data-testid="profile-unlock-submit">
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
      {status?.saved && (
        <div className="flex flex-wrap items-center gap-2">
          {status.available && (
            <Button type="button" size="sm" disabled={pending} onClick={() => savedPin("read")}>Use biometrics</Button>
          )}
          <Button type="button" variant="ghost" size="sm" disabled={pending} onClick={() => savedPin("forget")}>Forget saved PIN</Button>
        </div>
      )}
      {status?.available && !status.saved && (
        <label className="flex items-start gap-2 text-sm">
          <input type="checkbox" checked={remember} disabled={pending} className="mt-1"
            onChange={(e) => setRemember(e.target.checked)} />
          <span>Save PIN with biometrics on this device
            <span className="block text-xs text-muted-foreground">Anyone enrolled on this device can use it.</span>
          </span>
        </label>
      )}
      {target?.profile?.has_pin && (
        <Button type="button" variant="ghost" size="sm" disabled={pending} onClick={onChangeMethod}>
          {pin ? "Use account password" : "Use profile PIN"}
        </Button>
      )}
    </Dialog>
  );
}
