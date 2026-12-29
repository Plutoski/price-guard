// The breaker panel must never show visitors something the contracts would not do. These cases
// compare it with the steps the replay recorded on testnet; the error codes come from the source.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { FAKED, LOAN, POOL_USDC, START, act, deviationBps } from "../src/lib/breaker.ts";

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
const replay = JSON.parse(read("deployments/yieldblox-replay.json"));
const onChain = (pool, step) => replay.steps.find((s) => s.pool === pool && s.step === step).outcome;
const run = (...actions) => actions.reduce((r, a) => act(r.state, a), { state: START, outcome: null });

test("an honest price refuses the loan with the code testnet returned", () => {
  assert.equal(run("borrow").outcome.code, onChain("single-oracle", "control").Refused);
});

test("the faked price takes the same loan testnet lent", () => {
  const r = run("fake", "borrow");
  assert.equal(r.outcome.id, "lent");
  assert.equal(onChain("single-oracle", "borrow_1"), "Lent");
  assert.equal(POOL_USDC, Number(replay.liquidity_before.usdc));
  assert.equal(r.state.usdc, Number(replay.pools["single-oracle"].usdc_after));
  assert.equal(r.state.usdc, POOL_USDC - LOAN);
});

test("a tripped breaker sees testnet's deviation and refuses with testnet's code", () => {
  assert.equal(deviationBps(FAKED), onChain("breaker", "trip").Deviates);
  const r = run("fake", "trip", "borrow");
  assert.equal(r.outcome.code, onChain("breaker", "borrow_1").Refused);
  assert.equal(r.state.usdc, POOL_USDC);
});

test("it is a race: tripping after the loan does not bring the money back", () => {
  const r = run("fake", "borrow", "trip");
  assert.equal(r.outcome.id, "tripped");
  assert.equal(r.state.usdc, POOL_USDC - LOAN);
});

test("the pool reopens only once the price is honest again", () => {
  assert.equal(run("fake", "trip", "reset").state.paused, true);
  assert.equal(run("fake", "trip", "fix", "borrow").outcome.id, "borrowing-paused");
  assert.equal(run("fake", "trip", "fix", "reset").state.paused, false);
});

test("the breaker's refusals use the contract's error codes", () => {
  const source = read("contracts/pool-breaker/src/lib.rs");
  const code = (name) => Number(source.match(new RegExp(`${name} = (\\d+)`))[1]);
  assert.equal(run("trip").outcome.code, code("PricesAgree"));
  assert.equal(run("fake", "trip", "trip").outcome.code, code("AlreadyPaused"));
  assert.equal(run("reset").outcome.code, code("NotTripped"));
  assert.equal(run("fake", "trip", "reset").outcome.code, code("StillDisagree"));
});
