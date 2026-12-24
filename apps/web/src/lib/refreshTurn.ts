const TURN_KEY = "prism_refresh_v1";
/** A refresh slower than this loses its turn. A tab closed during one holds the others up this long. */
const CLAIM_MS = 30_000;
/** Long enough for another tab to see a claim, or to overwrite it with its own. */
const SETTLE_MS = 150;

interface Claim {
  id: string;
  login: string;
  until: number;
}

function readClaim(): Claim | null {
  try {
    const claim: unknown = JSON.parse(localStorage.getItem(TURN_KEY) ?? "null");
    if (!claim || typeof claim !== "object" || !("id" in claim) || !("login" in claim) || !("until" in claim)) return null;
    const { id, login, until } = claim;
    return typeof id === "string" && typeof login === "string" && typeof until === "number" ? { id, login, until } : null;
  } catch {
    return null;
  }
}

function taken(login: string): boolean {
  const claim = readClaim();
  if (claim?.login !== login) return false;
  // A closed tab leaves its claim behind, and a changed clock can put one far ahead.
  const left = claim.until - Date.now();
  return left > 0 && left <= CLAIM_MS;
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, SETTLE_MS));

/** Two tabs can claim at once. Both then wait, and the last one to write has the turn. */
async function claimTurn(login: string, signal: AbortSignal): Promise<string | null> {
  const id = crypto.getRandomValues(new Uint32Array(4)).join("-");
  for (;;) {
    signal.throwIfAborted();
    if (!taken(login)) {
      try {
        localStorage.setItem(TURN_KEY, JSON.stringify({ id, login, until: Date.now() + CLAIM_MS } satisfies Claim));
      } catch {
        // Without storage no other tab shares this login.
        return null;
      }
      await settle();
      // A hidden tab's timers run late. The claim still counts if nobody replaced it.
      if (readClaim()?.id === id) return id;
    }
    await settle();
  }
}

/** Runs `refresh` while no other tab of this browser is refreshing the same login. */
export async function refreshTurn<Result>(login: string, signal: AbortSignal, refresh: () => Promise<Result>): Promise<Result> {
  // Browsers offer locks only on secure pages. A worker on a plain LAN address isn't one.
  const locks: LockManager | undefined = navigator.locks;
  if (locks) return locks.request(`${TURN_KEY}:${login}`, { signal }, refresh);
  const id = await claimTurn(login, signal);
  try {
    signal.throwIfAborted();
    return await refresh();
  } finally {
    if (id && readClaim()?.id === id) localStorage.removeItem(TURN_KEY);
  }
}
