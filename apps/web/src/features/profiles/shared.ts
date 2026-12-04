import type { ProfileDto } from "@prism/api-client";

export const RATINGS = ["TV-Y", "G", "TV-G", "PG", "TV-PG", "PG-13", "TV-14", "R", "TV-MA"];

export const BITRATES: { label: string; value: number | null }[] = [
  { label: "No cap", value: null },
  { label: "500 kbps", value: 500_000 },
  { label: "1.5 Mbps", value: 1_500_000 },
  { label: "4 Mbps", value: 4_000_000 },
  { label: "8 Mbps", value: 8_000_000 },
];

/** A profile with any limit set: leaving it needs the account password. */
export const isRestricted = (p: ProfileDto | null | undefined) =>
  Boolean(p && (p.is_kids || p.max_content_rating || p.max_bitrate_bps));

export type UnlockTarget = { profile: ProfileDto | null; needs: "pin" | "password" };
