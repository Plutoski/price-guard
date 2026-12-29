// Shared types and formatting for Price Guard data, whether it comes from the
// deployment file (CLI JSON: big numbers as strings) or a live RPC read (bigints).

import raw from "../../data/testnet.json";
import rawReplay from "../../data/yieldblox-replay.json";

export const REPO_URL = "https://github.com/Plutoski/price-guard";
export const HACKATHON_URL = "https://dorahacks.io/hackathon/stellar-hacks-full-orbit/detail";
export const INCIDENT_URL =
  "https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain";
export const RPC_URL = "https://soroban-testnet.stellar.org";
export const EXPLORER = "https://stellar.expert/explorer/testnet";

/** Order matches the live guard's configured sources in scripts/deploy-testnet.sh. */
export const LIVE_SOURCE_NAMES = ["Reflector", "RedStone", "Chainlink"] as const;

export type Num = string | number | bigint;

/** On-chain `Status` is an integer enum. Index = discriminant. */
export const STATUS_LABELS = [
  "Used",
  "Unavailable",
  "Stale",
  "Future time",
  "Invalid price",
  "Outlier",
] as const;
export type StatusLabel = (typeof STATUS_LABELS)[number];

export const VERDICT_LABELS = ["Accepted", "Refused: not enough fresh", "Refused: sources disagree"] as const;

export const REFUSAL_REASONS: Record<number, string> = {
  2: "not enough fresh oracles",
  3: "oracles disagree",
  100: "guard unreachable",
  101: "math overflow",
};

export interface SourceReport {
  status: Num;
  price: Num;
  timestamp: Num;
  deviation_bps: Num;
}

export interface Report {
  verdict: Num;
  price: Num;
  decimals: Num;
  used: Num;
  spread_bps: Num;
  checked_at: Num;
  sources: SourceReport[];
}

export interface Scenario {
  id: string;
  title: string;
  expect: "approved" | "refused";
  setup_txs: string[];
  quote: { Approved?: { price: Num; max_borrow: Num; sources_used: Num } } & { Refused?: Num };
  quote_tx: string;
}

export interface Deployment {
  network: string;
  deployed_at: string;
  admin: string;
  oracles: Record<string, string>;
  live: {
    guard: string;
    guard_deploy_tx: string;
    lending_demo: string;
    lending_demo_deploy_tx: string;
    report_at_deploy: Report;
    quote_tx: string;
  };
  demo: { mock_oracles: string[]; guard: string; lending_demo: string; scenarios: Scenario[] };
}

/** `null` until the "Deploy to testnet" workflow has run and its file is committed. */
export const deployment: Deployment | null = "pending" in raw ? null : (raw as unknown as Deployment);

// ---------------------------------------------------------------- decoding

function toInt(v: Num): number {
  return typeof v === "number" ? v : Number(v);
}

/** Integer enums may arrive as numbers, numeric strings or (older CLIs) variant names. */
export function statusLabel(v: Num): StatusLabel {
  if (typeof v === "string" && Number.isNaN(Number(v))) {
    const hit = STATUS_LABELS.find((l) => l.replace(/\s/g, "").toLowerCase() === v.toLowerCase());
    return hit ?? "Unavailable";
  }
  return STATUS_LABELS[toInt(v)] ?? "Unavailable";
}

export function verdictIndex(v: Num): number {
  if (typeof v === "string" && Number.isNaN(Number(v))) {
    return v === "Accepted" ? 0 : v === "RefusedDisagreement" ? 2 : 1;
  }
  return toInt(v);
}

// ---------------------------------------------------------------- formatting

/** Fixed-point integer -> "$100,020.45". Uses bigint so 14-decimal prices stay exact. */
export function usd(value: Num, decimals: Num, fraction = 2): string {
  const d = toInt(decimals);
  const n = BigInt(value);
  const neg = n < BigInt(0);
  const abs = neg ? -n : n;
  const scale = BigInt(10) ** BigInt(d);
  const whole = abs / scale;
  const frac = (abs % scale).toString().padStart(d, "0").slice(0, fraction);
  const grouped = whole.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${neg ? "-" : ""}$${grouped}${fraction > 0 ? `.${frac}` : ""}`;
}

/** Seconds between two unix times as "42 s", "7 min", "2 h". */
export function age(fromUnix: Num, nowUnix: Num): string {
  const s = Math.max(0, toInt(nowUnix) - toInt(fromUnix));
  if (s < 90) return `${s} s`;
  if (s < 5400) return `${Math.round(s / 60)} min`;
  return `${Math.round(s / 3600)} h`;
}

export function bps(v: Num): string {
  const n = toInt(v);
  return n >= 10_000 ? `${(n / 100).toFixed(0)}%` : `${(n / 100).toFixed(2)}%`;
}

export function short(id: string, n = 6): string {
  return id.length > n * 2 ? `${id.slice(0, n)}…${id.slice(-4)}` : id;
}

export function utc(unix: Num): string {
  return new Date(toInt(unix) * 1000).toISOString().slice(11, 19) + " UTC";
}

export function day(unix: Num): string {
  return new Date(toInt(unix) * 1000).toISOString().slice(0, 10);
}

type ReplayPool = "single-oracle" | "guarded" | "breaker";

/** Output of the "Replay YieldBlox hack on testnet" workflow. */
interface Replay {
  manipulate_tx: string;
  recover_tx: string;
  steps: { pool: ReplayPool; step: string; tx: string }[];
}
const replay = "steps" in rawReplay ? (rawReplay as unknown as Replay) : null;

/** Transaction of one replay step, or `undefined` while the replay has not run. */
export function replayTx(pool: ReplayPool, step: string): string | undefined {
  return replay?.steps.find((s) => s.pool === pool && s.step === step)?.tx;
}

/** The replay's price manipulation and recovery. */
export const replayManipulateTx = replay?.manipulate_tx;
export const replayRecoverTx = replay?.recover_tx;
