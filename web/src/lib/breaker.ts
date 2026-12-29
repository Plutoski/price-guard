// The rules behind the "press the breaker" panel. Mirrors `trip` and `reset` in
// contracts/pool-breaker/src/lib.rs, and Blend's own refusals, with the prices and settings of
// the February replay (scripts/replay-yieldblox.sh). The cooldown before `reset` is skipped.

/** USTRY prices in the replay, 7 decimals. */
export const HONEST = 10_574_237;
export const FAKED = 1_067_372_830;
/** Largest gap the replay's breaker accepts between the pool's price and the guard's. */
export const BREAKER_LIMIT_BPS = 500;

/** The first February loan and what the pool held before it, in USDC with 7 decimals. */
export const LOAN = 10_001_967_040_837;
export const POOL_USDC = 15_000_000_000_000;

export interface PoolState {
  /** The price the pool's only oracle reports. Price Guard keeps reporting the honest one. */
  price: number;
  /** Blend's admin on-ice status, set by the breaker. */
  paused: boolean;
  usdc: number;
}

export const START: PoolState = { price: HONEST, paused: false, usdc: POOL_USDC };

export type Action = "fake" | "fix" | "borrow" | "trip" | "reset";

/** What happened. `code` is the error the real contract returns. */
export interface Outcome {
  id: "faked" | "fixed" | "lent" | "not-enough-collateral" | "borrowing-paused" | "tripped" | "prices-agree" | "already-paused" | "reopened" | "not-tripped" | "still-disagree" | "already-taken";
  code?: number;
}

export const deviationBps = (price: number) => Math.floor((Math.abs(price - HONEST) * 10_000) / HONEST);
const deviates = (s: PoolState) => deviationBps(s.price) > BREAKER_LIMIT_BPS;
export const loanTaken = (s: PoolState) => s.usdc < LOAN;

export function act(s: PoolState, action: Action): { state: PoolState; outcome: Outcome } {
  const same = (id: Outcome["id"], code?: number) => ({ state: s, outcome: { id, code } });
  switch (action) {
    case "fake":
      return { state: { ...s, price: FAKED }, outcome: { id: "faked" } };
    case "fix":
      return { state: { ...s, price: HONEST }, outcome: { id: "fixed" } };
    case "borrow":
      if (s.paused) return same("borrowing-paused", 1206);
      if (loanTaken(s)) return same("already-taken");
      if (!deviates(s)) return same("not-enough-collateral", 1205);
      return { state: { ...s, usdc: s.usdc - LOAN }, outcome: { id: "lent" } };
    case "trip":
      if (s.paused) return same("already-paused", 23);
      if (!deviates(s)) return same("prices-agree", 22);
      return { state: { ...s, paused: true }, outcome: { id: "tripped" } };
    case "reset":
      if (!s.paused) return same("not-tripped", 24);
      if (deviates(s)) return same("still-disagree", 26);
      return { state: { ...s, paused: false }, outcome: { id: "reopened" } };
  }
}
