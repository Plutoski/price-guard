"use client";

import { useCallback, useEffect, useState } from "react";
import {
  EXPLORER,
  LIVE_SOURCE_NAMES,
  REFUSAL_REASONS,
  RPC_URL,
  type Report,
  age,
  bps,
  day,
  short,
  statusLabel,
  usd,
  utc,
  verdictIndex,
} from "@/lib/guard";

type Origin = "snapshot" | "live";

interface Props {
  guard: string | null;
  /** Funded testnet account used as the (never-signing) source of the simulation. */
  reader: string | null;
  snapshot: Report | null;
}

const REFRESH_MS = 60_000;

/** Simulates `report()` on the guard. Read-only: nothing is signed or submitted. */
async function readReport(guard: string, reader: string): Promise<Report> {
  // Loaded on demand so the SDK never weighs on the first paint.
  const { Account, BASE_FEE, Contract, Networks, TransactionBuilder, rpc, scValToNative } = await import(
    "@stellar/stellar-sdk"
  );
  const server = new rpc.Server(RPC_URL);
  const tx = new TransactionBuilder(new Account(reader, "0"), {
    fee: BASE_FEE,
    networkPassphrase: Networks.TESTNET,
  })
    .addOperation(new Contract(guard).call("report"))
    .setTimeout(30)
    .build();
  const sim = await server.simulateTransaction(tx);
  if (rpc.Api.isSimulationError(sim) || !sim.result) {
    throw new Error("simulation failed");
  }
  return scValToNative(sim.result.retval) as Report;
}

export default function LiveBoard({ guard, reader, snapshot }: Props) {
  const [report, setReport] = useState<Report | null>(snapshot);
  const [origin, setOrigin] = useState<Origin>("snapshot");
  const [readAt, setReadAt] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    if (!guard || !reader) return;
    setBusy(true);
    try {
      const next = await readReport(guard, reader);
      setReport(next);
      setOrigin("live");
      setReadAt(Math.floor(Date.now() / 1000));
      setFailed(false);
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }, [guard, reader]);

  useEffect(() => {
    // First live read right after hydration, then once a minute.
    const first = setTimeout(refresh, 0);
    const timer = setInterval(refresh, REFRESH_MS);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [refresh]);

  const now = report ? Number(report.checked_at) : 0;
  const verdict = report ? verdictIndex(report.verdict) : -1;

  return (
    <figure className="board" aria-label="Live Price Guard reading for BTC/USD on Stellar testnet">
      <header className="board__head">
        <span className="board__pair">BTC/USD</span>
        {guard ? (
          <a href={`${EXPLORER}/contract/${guard}`} className="board__id">
            Guard {short(guard)}
          </a>
        ) : (
          <span className="board__id">Guard not deployed yet</span>
        )}
      </header>

      <table className="board__table">
        <thead>
          <tr>
            <th scope="col">Oracle</th>
            <th scope="col">State</th>
            <th scope="col" className="num">
              Price
            </th>
            <th scope="col" className="num">
              Age
            </th>
          </tr>
        </thead>
        <tbody>
          {LIVE_SOURCE_NAMES.map((name, i) => {
            const s = report?.sources[i];
            const label = s ? statusLabel(s.status) : "Unavailable";
            const hasPrice = s && BigInt(s.price) > BigInt(0);
            return (
              <tr key={name} data-state={label.toLowerCase().replace(/\s/g, "-")}>
                <th scope="row">{name}</th>
                <td>
                  <span className="state">{s ? label : "Awaiting deploy"}</span>
                </td>
                <td className="num" data-empty={!hasPrice}>
                  {hasPrice ? usd(s.price, report!.decimals) : "none"}
                </td>
                <td className="num" data-empty={!(s && Number(s.timestamp) > 0)}>
                  {s && Number(s.timestamp) > 0 ? age(s.timestamp, now) : "none"}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>

      <div className="plate" data-verdict={verdict}>
        {report && verdict === 0 ? (
          <>
            <span className="plate__label">Guarded price</span>
            <span className="plate__figure num">{usd(report.price, report.decimals)}</span>
            <span className="plate__note">
              {String(report.used)} of {LIVE_SOURCE_NAMES.length} oracles agree, spread {bps(report.spread_bps)}
            </span>
          </>
        ) : report ? (
          <>
            <span className="plate__label">Refused</span>
            <span className="plate__figure">No price</span>
            <span className="plate__note">
              {verdict === 2 ? REFUSAL_REASONS[3] : REFUSAL_REASONS[2]}: the guard would rather say nothing
            </span>
          </>
        ) : (
          <>
            <span className="plate__label">Not deployed yet</span>
            <span className="plate__figure">Pending</span>
            <span className="plate__note">Run the testnet deploy workflow to fill this board</span>
          </>
        )}
      </div>

      <footer className="board__foot">
        <span className="board__origin" data-live={origin === "live"} key={readAt ?? 0}>
          {origin === "live" && readAt
            ? `Live from testnet, read ${utc(readAt)}`
            : report
              ? `Snapshot from deploy, ${day(now)} ${utc(now)}`
              : "No reading yet"}
        </span>
        <span className="board__failed" role="status">
          {failed ? "Could not reach testnet. These prices are not current." : ""}
        </span>
        <button type="button" className="board__refresh" onClick={refresh} disabled={busy || !guard}>
          {busy ? "Reading" : "Read again"}
        </button>
      </footer>
    </figure>
  );
}
