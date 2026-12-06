import { useEffect, useState } from "react";
import type { DeviceCodeLookupResponse } from "@prism/api-client";
import { CheckCircle2, Tv } from "lucide-react";
import { Button, Dialog, Field, Input, Select, errorText } from "@prism/ui";
import { useProfiles } from "../../lib/queries";
import { prismClient, useAuthStore } from "../../lib/store";
import { clearLinkParamsFromUrl, formatUserCodeInput } from "./tvMode";

/** Approves or declines a TV / device sign-in code from Settings -> General or a QR deep link. */
export function LinkDeviceDialog({
  initialCode = "",
  onClose,
}: {
  initialCode?: string;
  onClose: () => void;
}) {
  const user = useAuthStore((s) => s.user);
  const profilesData = useProfiles().data;
  const profiles = profilesData?.profiles ?? [];
  const activeProfileId = profilesData?.active_profile_id ?? null;

  const [code, setCode] = useState(() => formatUserCodeInput(initialCode));
  const [lookup, setLookup] = useState<DeviceCodeLookupResponse | null>(null);
  const [profileId, setProfileId] = useState<string>(activeProfileId ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [approvedName, setApprovedName] = useState<string | null>(null);

  useEffect(() => {
    if (activeProfileId) setProfileId(activeProfileId);
  }, [activeProfileId]);

  // Automatically check the code once all 8 letters/numbers are entered.
  useEffect(() => {
    const clean = code.replace(/[^A-Z0-9]/g, "");
    if (clean.length < 8) {
      setLookup(null);
      return;
    }
    let cancelled = false;
    setError(null);
    prismClient
      .lookupDeviceCode(code)
      .then((res) => {
        if (!cancelled) setLookup(res);
      })
      .catch((err) => {
        if (!cancelled) {
          setLookup(null);
          setError(errorText(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [code]);

  const finishClose = () => {
    clearLinkParamsFromUrl();
    onClose();
  };

  const submit = async (approve: boolean) => {
    const clean = code.replace(/[^A-Z0-9]/g, "");
    if (clean.length !== 8) {
      setError("Enter the 8-character code shown on your TV.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await prismClient.approveDeviceCode({
        user_code: code,
        approve,
        profile_id: approve ? profileId || null : null,
      });
      clearLinkParamsFromUrl();
      if (approve) {
        setApprovedName(lookup?.device_name ?? "TV");
      } else {
        onClose();
      }
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onClose={finishClose}
      title="Link a TV or device"
      onSubmit={() => void submit(true)}
      error={error}
      data-testid="link-device-dialog"
      footer={
        approvedName ? (
          <Button type="button" size="sm" onClick={finishClose} data-testid="link-device-close">
            Done
          </Button>
        ) : (
          <>
            <Button type="button" variant="ghost" size="sm" onClick={finishClose}>
              Cancel
            </Button>
            {lookup && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy}
                onClick={() => void submit(false)}
                data-testid="link-device-deny"
              >
                Decline
              </Button>
            )}
            <Button type="submit" size="sm" disabled={busy || code.replace(/[^A-Z0-9]/g, "").length !== 8} data-testid="link-device-approve">
              Allow sign-in
            </Button>
          </>
        )
      }
    >
      {approvedName ? (
        <div className="flex items-center gap-3 py-2" data-testid="link-device-done">
          <div className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-950 text-tint-300">
            <CheckCircle2 className="size-5" />
          </div>
          <div className="text-sm">
            <p className="font-medium">{approvedName} is signed in.</p>
            <p className="text-xs text-muted-foreground">Your TV will open your library in a moment.</p>
          </div>
        </div>
      ) : (
        <div className="space-y-4">
          <Field label="Code on the TV" hint="8 letters and numbers, such as KJ4M-T7QX.">
            <Input
              value={code}
              placeholder="KJ4M-T7QX"
              autoCapitalize="characters"
              autoComplete="off"
              spellCheck={false}
              className="font-mono tracking-widest uppercase"
              onChange={(e) => setCode(formatUserCodeInput(e.target.value))}
              data-testid="link-device-code"
            />
          </Field>

          {lookup && (
            <div className="flex items-center gap-3 rounded-lg bg-wash/[0.04] px-3 py-2.5" data-testid="link-device-preview">
              <div className="grid size-9 shrink-0 place-items-center rounded-full bg-tint-950 text-tint-300">
                <Tv className="size-4" />
              </div>
              <div className="min-w-0 text-sm">
                <div className="truncate font-medium">{lookup.device_name}</div>
                <div className="truncate text-xs text-muted-foreground">{lookup.platform}</div>
              </div>
            </div>
          )}

          {activeProfileId === null && profiles.length > 0 && (
            <Field label="Profile for this TV">
              <Select value={profileId} onChange={(e) => setProfileId(e.target.value)} data-testid="link-device-profile">
                <option value="">{user?.display_name ?? "Main profile"} (Main)</option>
                {profiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                    {p.is_kids ? " (Kids)" : ""}
                  </option>
                ))}
              </Select>
            </Field>
          )}
        </div>
      )}
    </Dialog>
  );
}
