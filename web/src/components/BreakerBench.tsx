"use client";

import { useState } from "react";
import { EXPLORER, replayManipulateTx, replayRecoverTx, replayTx, usd } from "@/lib/guard";
import { type Action, FAKED, HONEST, type Outcome, START, act, loanTaken } from "@/lib/breaker";

/** Each result, and the transaction where the same step happened on testnet. */
const RESULTS: Record<Outcome["id"], { figure: string; note: string; tx?: string }> = {
  faked: { figure: "Price faked", note: "The pool now believes USTRY is worth 100 times more.", tx: replayManipulateTx },
  fixed: { figure: "Price honest", note: "The pool's oracle reports the real price again.", tx: replayRecoverTx },
  lent: {
    figure: "$1M gone",
    note: "The pool trusted its only oracle. Pressing the breaker now stops the next loan, not this one.",
    tx: replayTx("single-oracle", "borrow_1"),
  },
  "not-enough-collateral": {
    figure: "Loan refused",
    note: "At the real price the attacker's collateral is far too small.",
    tx: replayTx("single-oracle", "control"),
  },
  "borrowing-paused": {
    figure: "Loan refused",
    note: "The breaker paused borrowing, so no new loan goes out.",
    tx: replayTx("breaker", "borrow_1"),
  },
  "already-taken": { figure: "Already taken", note: "The attacker has this loan. Start again to protect the pool in time." },
  tripped: {
    figure: "Borrowing paused",
    note: "You needed no permission: the two prices were too far apart. Users can still repay and withdraw.",
    tx: replayTx("breaker", "trip"),
  },
  "prices-agree": { figure: "Breaker refused", note: "The prices agree, so nobody can pause this pool." },
  "already-paused": { figure: "Already paused", note: "Borrowing is stopped. Now try the loan." },
  reopened: {
    figure: "Pool reopened",
    note: "The prices agree again, so anyone can lift the pause.",
    tx: replayTx("breaker", "reset"),
  },
  "not-tripped": { figure: "Nothing to reopen", note: "The breaker has not paused this pool." },
  "still-disagree": { figure: "Still paused", note: "The prices still disagree. Fix the price first." },
};

/** To the nearest cent, like the replay table below the panel. */
const price = (p: number) => usd(Math.round(p / 1e5), 2, 2);

export default function BreakerBench() {
  const [pool, setPool] = useState(START);
  const [outcome, setOutcome] = useState<Outcome | null>(null);

  const faked = pool.price === FAKED;
  const taken = loanTaken(pool);
  const result = outcome ? RESULTS[outcome.id] : null;
  const tone = outcome?.id === "lent" ? "lost" : pool.paused ? "paused" : "open";
  /** The step that moves the story on, shown as the filled button. */
  const next: Action = !faked && !pool.paused ? "fake" : pool.paused ? (outcome?.id === "tripped" ? "borrow" : faked ? "fix" : "reset") : "trip";

  const press = (action: Action) => {
    const r = act(pool, action);
    setPool(r.state);
    setOutcome(r.outcome);
  };
  const button = (action: Action, label: string) => (
    <button type="button" className="breaker__button" data-next={next === action} onClick={() => press(action)}>
      {label}
    </button>
  );

  return (
    <div className="board breaker" role="group" aria-labelledby="breaker-title">
      <div className="board__head">
        <span id="breaker-title" className="board__pair">
          Blend pool under attack
        </span>
        <span className="board__id">Simulation</span>
      </div>
      <dl className="breaker__facts">
        <div>
          <dt>Pool&rsquo;s oracle says</dt>
          <dd className="num" data-bad={faked}>
            {price(pool.price)}
          </dd>
        </div>
        <div>
          <dt>Price Guard says</dt>
          <dd className="num">{price(HONEST)}</dd>
        </div>
        <div>
          <dt>USDC in the pool</dt>
          <dd className="num" data-bad={taken}>
            {usd(pool.usdc, 7, 0)}
          </dd>
        </div>
      </dl>
      <div className="breaker__buttons">
        {button(faked ? "fix" : "fake", faked ? "Fix the price" : "Fake the price")}
        {button("borrow", "Take the $1M loan")}
        {button("trip", "Press the breaker")}
        {button("reset", "Reopen the pool")}
      </div>
      <div className="breaker__result" data-tone={tone} role="status">
        <span className="breaker__figure">{result ? result.figure : "Borrowing open"}</span>
        <span className="plate__note">
          {result ? result.note : "Fake the price, then race the attacker to the breaker."}
          {outcome?.code ? ` Error ${outcome.code}.` : ""}
        </span>
        {result?.tx ? (
          <a className="breaker__tx" href={`${EXPLORER}/tx/${result.tx}`}>
            See this step on testnet
          </a>
        ) : null}
      </div>
      <div className="breaker__foot">
        <p>Runs in your browser with the contract&rsquo;s rules and the February prices. The wait before reopening is skipped.</p>
        <button
          type="button"
          className="board__refresh"
          disabled={outcome === null}
          onClick={() => {
            setPool(START);
            setOutcome(null);
          }}
        >
          Start again
        </button>
      </div>
    </div>
  );
}
