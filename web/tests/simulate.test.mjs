// The "Try to fool it" panel must never tell visitors something the contract would not do.
// The first four cases compare it with the results the demo guard recorded on testnet.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { loan, simulate } from "../src/lib/simulate.ts";

const deployment = JSON.parse(readFileSync(new URL("../../deployments/testnet.json", import.meta.url), "utf8"));
const onChain = (id) => deployment.demo.scenarios.find((s) => s.id === id).quote;

/** The panel works in cents, the lending demo in 7 decimals. */
const approved = (id) => Number(onChain(id).Approved.max_borrow) / 1e5;

test("three honest oracles lend what testnet lent", () => {
  const r = simulate(["honest", "honest", "honest"]);
  assert.equal(loan(r.price), approved("healthy"));
  assert.equal(r.used, Number(onChain("healthy").Approved.sources_used));
});

test("one pumped oracle is voted out, as on testnet", () => {
  const r = simulate(["honest", "honest", "pumped"]);
  assert.equal(r.sources[2].status, "Outlier");
  assert.equal(loan(r.price), approved("pump"));
  assert.equal(r.used, Number(onChain("pump").Approved.sources_used));
});

test("two stale oracles are refused with the code testnet returned", () => {
  const r = simulate(["honest", "stale", "stale"]);
  assert.equal(r.price, null);
  assert.equal(r.refusal, onChain("stale").Refused);
});

// Testnet had the last two 20% apart; the panel's only wrong price is 10x. Same rule, same code.
test("one oracle offline and two apart are refused with the code testnet returned", () => {
  const r = simulate(["honest", "pumped", "down"]);
  assert.equal(r.price, null);
  assert.equal(r.refusal, onChain("disagree").Refused);
});

// Same outcome as `known_limit_a_colluding_majority_wins` in contracts/price-guard/src/test.rs.
test("a lying majority wins, and the panel says so", () => {
  const r = simulate(["pumped", "pumped", "honest"]);
  assert.equal(r.sources[2].status, "Outlier");
  assert.equal(r.fooled, true);
});

test("no single bad oracle moves the loan by more than the honest spread", () => {
  for (const bad of ["pumped", "stale", "down"]) {
    for (let i = 0; i < 3; i++) {
      const r = simulate([0, 1, 2].map((j) => (i === j ? bad : "honest")));
      assert.ok(Math.abs(loan(r.price) - 5_000_000) <= 1_000, `${bad} at ${i}`);
      assert.equal(r.fooled, false);
    }
  }
});
