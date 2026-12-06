import { useState } from "react";
import { Button, Dialog, Field, Input, Select, Switch, errorText } from "@prism/ui";
import { prismClient } from "../../lib/store";
import { BITRATES, RATINGS } from "./shared";

/**
 * New sub-profile: kids flag, rating cap, streaming cap and an optional PIN. With `userId`, it's
 * added to that user's account (an admin managing them).
 */
export function NewProfileDialog({ onCreated, onBack, userId }: { onCreated: () => Promise<unknown>; onBack: () => void; userId?: string }) {
  const [name, setName] = useState("");
  const [kids, setKids] = useState(true);
  const [rating, setRating] = useState("PG");
  const [bitrate, setBitrate] = useState<number | null>(null);
  const [pin, setPin] = useState("");
  const [error, setError] = useState<string | null>(null);

  return (
    <Dialog
      open
      onClose={onBack}
      title="New profile"
      dismissible={false}
      error={error}
      errorTestId="profile-error"
      data-testid="profiles-dialog"
      onSubmit={async () => {
        setError(null);
        try {
          const req = {
            name: name.trim(),
            avatar: null,
            is_kids: kids,
            max_content_rating: rating || null,
            allow_unrated: !kids,
            max_bitrate_bps: bitrate,
            pin: pin || null,
          };
          await (userId ? prismClient.createUserProfile(userId, req) : prismClient.createProfile(req));
          await onCreated();
          onBack();
        } catch (err) {
          setError(errorText(err));
        }
      }}
      footer={
        <>
          <Button type="button" variant="ghost" size="sm" onClick={onBack}>
            Back
          </Button>
          <Button type="submit" size="sm" disabled={!name.trim()} data-testid="create-profile-btn">
            Add profile
          </Button>
        </>
      }
    >
      <Field label="Name">
        <Input value={name} onChange={(e) => setName(e.target.value)} data-testid="new-profile-name" />
      </Field>
      <Switch
        label="Kids profile"
        hint="Hides unrated titles"
        checked={kids}
        onChange={(e) => {
          setKids(e.target.checked);
          if (e.target.checked && !rating) setRating("PG");
        }}
        data-testid="new-profile-kids"
      />
      <div className="grid grid-cols-2 gap-3">
        <Field label="Ratings">
          <Select value={rating} onChange={(e) => setRating(e.target.value)} data-testid="new-profile-rating">
            {!kids && <option value="">Any</option>}
            {RATINGS.map((r) => (
              <option key={r} value={r}>
                Up to {r}
              </option>
            ))}
          </Select>
        </Field>
        <Field label="Streaming quality">
          <Select value={bitrate ?? ""} onChange={(e) => setBitrate(e.target.value ? Number(e.target.value) : null)} data-testid="new-profile-bitrate">
            {BITRATES.map((b) => (
              <option key={b.label} value={b.value ?? ""}>
                {b.label}
              </option>
            ))}
          </Select>
        </Field>
      </div>
      <Field label="PIN" hint="Optional, 4–8 digits">
        <Input inputMode="numeric" value={pin} onChange={(e) => setPin(e.target.value)} data-testid="new-profile-pin" />
      </Field>
    </Dialog>
  );
}
