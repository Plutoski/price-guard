"use client";

import { useState } from "react";
import { REFUSAL_REASONS, usd } from "@/lib/guard";
import { type Condition, loan, reported, simulate } from "@/lib/simulate";

const NAMES = ["Oracle A", "Oracle B", "Oracle C"] as const;
const OPTIONS: { value: Condition; label: string }[] = [
  { value: "honest", label: "Honest" },
  { value: "pumped", label: "10x" },
  { value: "stale", label: "2 h old" },
  { value: "down", label: "Offline" },
];
/** Opens on the February attack: the one oracle a single-source lender trusts is pumped. */
const START: Condition[] = ["pumped", "honest", "honest"];
const HONEST: Condition[] = ["honest", "honest", "honest"];

const dollars = (cents: number) => usd(cents, 2, 0);

export default function AttackBench() {
  const [conditions, setConditions] = useState<Condition[]>(START);
  const result = simulate(conditions);
  const alone = reported(0, conditions[0]);
  const aloneBad = conditions[0] === "pumped" || conditions[0] === "stale";
  const allHonest = conditions.every((c) => c === "honest");

  const set = (i: number, value: Condition) => setConditions((prev) => prev.map((c, j) => (j === i ? value : c)));

  return (
    <div className="bench">
      <div className="bench__controls">
        {NAMES.map((name, i) => {
          const s = result.sources[i];
          return (
            <fieldset key={name} className="bench__oracle">
              <legend className="visually-hidden">{name} reports</legend>
              <div className="bench__reading" data-state={s.status.toLowerCase()}>
                <span className="bench__name">{name}</span>
                <span className="bench__price num">{s.price === null ? "none" : dollars(s.price)}</span>
                <span className="bench__status">{s.status}</span>
              </div>
              <div className="bench__options">
                {OPTIONS.map((o) => (
                  <label key={o.value} className="bench__option">
                    <input
                      type="radio"
                      name={`oracle-${i}`}
                      value={o.value}
                      checked={conditions[i] === o.value}
                      onChange={() => set(i, o.value)}
                    />
                    <span>{o.label}</span>
                  </label>
                ))}
              </div>
            </fieldset>
          );
        })}
      </div>

      <div className="bench__result">
        <div className="bench__lender" data-bad={aloneBad}>
          <span className="plate__label">Lender trusting Oracle A alone</span>
          <span className="bench__figure num">{alone === null ? "No price" : `Lends ${dollars(loan(alone))}`}</span>
          <span className="plate__note">
            {conditions[0] === "pumped"
              ? "Ten times too much, against 1 BTC"
              : conditions[0] === "stale"
                ? "On a price two hours old"
                : conditions[0] === "down"
                  ? "Its only oracle is offline"
                  : "Correct, as long as that one oracle is"}
          </span>
        </div>
        <div className="bench__lender bench__lender--guard" data-bad={result.fooled} data-refused={result.price === null}>
          <span className="plate__label">Lender using Price Guard</span>
          <span className="bench__figure num">
            {result.price === null ? "Refused" : `Lends ${dollars(loan(result.price))}`}
          </span>
          <span className="plate__note">
            {result.refusal !== null
              ? `Error ${result.refusal}, ${REFUSAL_REASONS[result.refusal]}`
              : result.fooled
                ? "Most oracles lied together. The guard needs an honest majority"
                : `${result.used} of 3 oracles agree`}
          </span>
        </div>
        {/* One sentence for screen readers, instead of announcing every figure that moves. */}
        <p className="visually-hidden" role="status">
          {result.price === null
            ? `Price Guard refused: ${REFUSAL_REASONS[result.refusal ?? 0]}.`
            : `Price Guard lends ${dollars(loan(result.price))}${result.fooled ? ", which is wrong" : ""}.`}
        </p>
      </div>

      <div className="bench__foot">
        <p>Runs in your browser with the contract&rsquo;s rule: median, 2% limit, at least two oracles.</p>
        <button type="button" className="board__refresh" onClick={() => setConditions(HONEST)} disabled={allHonest}>
          Make all honest
        </button>
      </div>
    </div>
  );
}
