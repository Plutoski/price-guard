// The guard's decision rule, for the "try to fool it" panel. Mirrors `evaluate` in
// contracts/price-guard/src/lib.rs with the demo guard's settings (scripts/deploy-testnet.sh):
// drop unusable, take the median, drop outliers, then take the median of what is left.
// Prices are whole US dollars in integer cents.

export const MIN_SOURCES = 2;
export const MAX_DEVIATION_BPS = 200;
const LTV_BPS = 5_000;

export type Condition = "honest" | "pumped" | "stale" | "down";
export type SimStatus = "Used" | "Outlier" | "Stale" | "Unavailable";

/** The demo's three honest prices, in cents. */
export const HONEST_CENTS = [10_000_000, 10_002_000, 9_999_000] as const;

export interface Simulated {
  sources: { price: number | null; status: SimStatus }[];
  /** Agreed price in cents, or `null` when the guard refuses. */
  price: number | null;
  /** Contract error code: 2 not enough fresh oracles, 3 oracles disagree. */
  refusal: 2 | 3 | null;
  used: number;
  /** A majority was manipulated the same way, so the agreed price is wrong. */
  fooled: boolean;
}

function median(values: number[]): number {
  const v = [...values].sort((a, b) => a - b);
  const mid = v.length >> 1;
  return v.length % 2 ? v[mid] : Math.floor((v[mid - 1] + v[mid]) / 2);
}

const deviationBps = (p: number, m: number) => Math.floor((Math.abs(p - m) * 10_000) / m);

export function reported(i: number, c: Condition): number | null {
  if (c === "down") return null;
  return c === "pumped" ? HONEST_CENTS[i] * 10 : HONEST_CENTS[i];
}

export function simulate(conditions: readonly Condition[]): Simulated {
  const sources = conditions.map((c, i) => ({
    price: reported(i, c),
    status: (c === "down" ? "Unavailable" : c === "stale" ? "Stale" : "Used") as SimStatus,
  }));
  const usable = () => sources.flatMap((s) => (s.status === "Used" && s.price !== null ? [s.price] : []));

  if (usable().length < MIN_SOURCES) return { sources, price: null, refusal: 2, used: 0, fooled: false };

  const m = median(usable());
  for (const s of sources) {
    if (s.status === "Used" && s.price !== null && deviationBps(s.price, m) > MAX_DEVIATION_BPS) s.status = "Outlier";
  }
  const used = usable().length;
  if (used < MIN_SOURCES) return { sources, price: null, refusal: 3, used: 0, fooled: false };

  const fooled = sources.some((s, i) => s.status === "Used" && conditions[i] === "pumped");
  return { sources, price: median(usable()), refusal: null, used, fooled };
}

/** What the lending demo would lend against 1 BTC at this price, in cents. */
export const loan = (cents: number) => Math.floor((cents * LTV_BPS) / 10_000);
