# Price Guard

**One price, three oracles, no blind trust.** A Soroban contract that reads Reflector, RedStone and Chainlink on Stellar, takes the median, and **refuses** to answer when prices are stale, missing or manipulated.

[![CI](https://github.com/Plutoski/price-guard/actions/workflows/ci.yml/badge.svg)](https://github.com/Plutoski/price-guard/actions/workflows/ci.yml)
![tests](https://img.shields.io/badge/contract%20tests-33%20passing-2b5cff)
![network](https://img.shields.io/badge/Stellar-testnet-0b1020)
![license](https://img.shields.io/badge/license-MIT-lightgrey)

- **Live site:** https://price-guard-theta.vercel.app (the board reads the live guard from testnet in your browser)
- **Proof on testnet:** see [Testnet proof](#testnet-proof): every scenario links to its transaction
- **Drop-in for Blend:** [Guard Oracle](#drop-in-for-blend-pools) is a SEP-40 oracle, tested against the real Blend v2 pool contract
- **Built for:** [Stellar Hacks: Full Orbit](https://dorahacks.io/hackathon/stellar-hacks-full-orbit/detail)

> **Status:** testnet only. The live guard reads real oracle feeds; the attack scenarios use mock oracles we control (you cannot pump Reflector). The lending demo computes limits and moves no tokens. Details in [What is real](#what-is-real-and-what-is-not).

---

## The problem

Most lending and trading contracts trust **one** oracle. When that feed stops updating, or one source is manipulated, the contract keeps lending against a wrong price. Stellar now has three oracle families (Reflector, RedStone, and Chainlink since October 2026), each with a different interface, decimal scale and timestamp unit, so using more than one is real work.

## What Price Guard does

```text
          Reflector (SEP-40)   RedStone feed   Chainlink proxy
                 │                  │                 │
                 └──── 1. read every source, normalise decimals + seconds
                                    │
                      2. drop unavailable / stale / future / ≤ 0
                                    │
                      3. median → drop anything > max_deviation from it
                                    │
               4. ≥ min_sources agree?  ── yes ──► GuardedPrice
                                    └──── no ───► GuardError (2 stale, 3 disagree)
```

- `get_price() -> Result<GuardedPrice, GuardError>`: the price your contract uses, or a typed refusal.
- `report() -> Report`: per-source status (`Used`, `Unavailable`, `Stale`, `FutureTimestamp`, `InvalidPrice`, `Outlier`) plus the verdict. This powers the website's live board.
- A source that can't be read (wrong interface, no data, overflow) is **never** turned into a price. It is marked `Unavailable`.

**Why Stellar's oracles are load-bearing here:** remove the oracle reads and the contract has nothing to guard. The adapters in [`contracts/price-guard/src/sources.rs`](contracts/price-guard/src/sources.rs) call:

| Oracle | Call | Arrives as |
|---|---|---|
| Reflector (and any SEP-40 oracle) | `lastprice(asset)`, `decimals()` | `i128`, seconds |
| RedStone single feed | `read_price_and_timestamp()`, `decimals()` | `U256`, milliseconds |
| Chainlink Data Feeds proxy | `latest_round(feed_id, 18)` | `I256`, 18 decimals |

Testnet addresses and where each interface comes from: [`docs/ORACLES.md`](docs/ORACLES.md).

## Drop-in for Blend pools

A Blend pool takes **one oracle address** and calls SEP-40 `lastprice(Asset::Stellar(token))` and `decimals()`. [`contracts/guard-oracle`](contracts/guard-oracle/src/lib.rs) is that oracle: each asset is priced by its own Price Guard, and when a guard refuses, `lastprice` returns `None`, so the pool stops instead of lending on a bad price. Switching a pool to it is one address change.

[`tests/blend.rs`](contracts/guard-oracle/tests/blend.rs) runs the **unmodified Blend v2 pool WASM** (from `blend-contract-sdk` 2.25.0, MIT, [fixtures](contracts/guard-oracle/tests/fixtures/blend/README.md)) with two identical pools, 1,000,000 USDC of liquidity, and an attacker holding 1 BTC worth $100,000:

| Attack | Pool on one oracle | Pool on Guard Oracle |
|---|---|---|
| One of three feeds pumped 10x | **lends 300,000 USDC** | refuses; the honest $50,000 loan still works |
| Every feed 2 hours old | **keeps lending** | stops lending |

Run it: `cargo test -p guard-oracle --test blend`. It runs in CI on every push.

## Testnet proof

Run by the **Deploy to testnet** workflow ([`.github/workflows/deploy-testnet.yml`](.github/workflows/deploy-testnet.yml) → [`scripts/deploy-testnet.sh`](scripts/deploy-testnet.sh)). The script fails if any scenario does not produce its expected outcome. Full output: [`deployments/testnet.json`](deployments/testnet.json).

| Contract / scenario | Expected | Result | Transaction |
|---|---|---|---|
| Live guard [`CDEYOS…SXSO`](https://stellar.expert/explorer/testnet/contract/CDEYOSVEWH24RKXY5QXWTCZP3Q2WNOEK2HQAAO36SH7WSODSBFBESXSO) (Reflector + RedStone + Chainlink BTC/USD) | deployed | `report()`: 3 of 3 oracles used, guarded price $45,137.61, spread 0.01% | [`3444d303…`](https://stellar.expert/explorer/testnet/tx/3444d303beb1608d66754a67fc3881651c8d191f322dd804dd962b2d8fb0341e) |
| Live Guard Oracle [`CD6ATX…TYDG`](https://stellar.expert/explorer/testnet/contract/CD6ATXFR3MNTAAW2GXIKRVDHGO6P4FJWAUYSG4RZEVJBFNHNHQN6TYDG), `lastprice(BTC)` | guarded price | $45,137.61 at 7 decimals | [`50e8f23a…`](https://stellar.expert/explorer/testnet/tx/50e8f23acedbb91dd4ad4c3bea1fd957298d6e7328a6459dc3445a456f013348) (set_feed) |
| Three healthy oracles agree | approve | approved: lend $50,000 (3 oracles used) | [`8d7244e1…`](https://stellar.expert/explorer/testnet/tx/8d7244e17ffca043e8b3abe3295ba72959fa21988d738c7ef206b2c350e75ee4) |
| One oracle pumped 10x | approve at honest price | approved: lend $50,005 (2 oracles used) | [`1fa66f9d…`](https://stellar.expert/explorer/testnet/tx/1fa66f9da8f53a713cb7498905e1c45be332004eceb9dfbff17ebe54f43daa13) |
| Two oracles 2h stale | refuse (code 2) | refused, code 2; Guard Oracle `lastprice` = none | [`d6b3fc36…`](https://stellar.expert/explorer/testnet/tx/d6b3fc367eb8ed3c9c1e3e45306d93996638442ab70c73ccbbfa5441f943466c) |
| One down, two 20% apart | refuse (code 3) | refused, code 3; Guard Oracle `lastprice` = none | [`0ea12191…`](https://stellar.expert/explorer/testnet/tx/0ea12191d596d653eb7d83f3d905d25a9bec1d81094a95611c0001b0e5907fc2) |

Deployed 2026-12-21 16:29 UTC. Testnet BTC prices are test data, not market prices.

## Try it

**Website:** the live board reads `report()` from testnet in your browser (a read-only simulation, nothing is signed).

**Command line** (needs the [Stellar CLI](https://developers.stellar.org/docs/tools/cli)):

```bash
# the live guard's verdict right now
stellar contract invoke --network testnet --source <any-funded-key> \
  --id CDEYOSVEWH24RKXY5QXWTCZP3Q2WNOEK2HQAAO36SH7WSODSBFBESXSO -- report
```

## How to run

Requirements: Rust (stable) with the `wasm32v1-none` target, Node 22, and the Stellar CLI v23 or newer.

```bash
# contracts: 33 tests, including the Blend pool test (CI also runs cargo fmt --check and clippy)
cargo test

# build the WASM
stellar contract build

# deploy everything to testnet and run the 4 scenarios (creates a throwaway funded key)
./scripts/deploy-testnet.sh          # writes deployments/testnet.json

# website (reads deployments/testnet.json if present)
cd web && npm ci && npm run dev      # http://localhost:3000
```

No environment variables or secrets are needed. The deploy script generates its own testnet key.

## Tests

`cargo test` runs 33 tests across the four contracts. Highlights:

| Test | Shows |
|---|---|
| `a_manipulated_source_is_voted_out` | a +50% feed is marked `Outlier`; the price comes from the honest median |
| `a_pumped_oracle_cannot_inflate_the_loan` | a 10x pump leaves the borrow limit unchanged |
| `too_many_stale_sources_are_refused` | `NotEnoughFreshSources`, no price returned |
| `two_disagreeing_sources_are_refused` | `SourcesDisagree`, and `report().price == 0` |
| `reads_redstone_and_chainlink_formats` | U256 / milliseconds and I256 / 18 decimals normalise to the same price |
| `wrong_interface_is_unavailable_not_a_crash` | pointing a source at the wrong contract can't break the guard |
| `invalid_configs_are_rejected`, `only_admin_can_change_config` | config safety |
| `pumping_one_oracle_drains_the_naive_pool_but_not_the_guarded_one` | real Blend v2 pool: single oracle lends 300k USDC, Guard Oracle refuses |
| `stale_oracles_stop_the_guarded_pool` | real Blend v2 pool: keeps lending on 2h-old prices unless guarded |
| `speaks_sep40_through_the_client_blend_uses` | Guard Oracle answers through a verbatim copy of `sep-40-oracle`'s client |

## Use it from your contract

```rust
let guard = GuardClient::new(&env, &guard_id);
match guard.try_get_price() {
    Ok(Ok(p)) => lend_against(p.price, p.decimals),
    Err(Ok(reason)) => panic_with_error!(&env, reason), // 2 stale, 3 disagree
    _ => panic_with_error!(&env, Error::GuardDown),
}
```

See [`contracts/lending-demo`](contracts/lending-demo/src/lib.rs) for a complete consumer that records every approve/refuse decision as an event.

## What is real and what is not

| Piece | State |
|---|---|
| Price Guard contract (median, staleness, deviation, quorum, three oracle adapters) | Real, tested, deployed to **testnet** |
| Live guard reading Reflector, RedStone, Chainlink BTC/USD | Real testnet feeds. Testnet feeds update slowly (we saw 30 to 60 minute gaps), so the live guard accepts prices up to **2 hours** old; the attack-demo guard uses **10 minutes**. A source past its limit shows `Stale` on the board |
| Attack scenarios | **Mock oracles** ([`contracts/mock-oracle`](contracts/mock-oracle/src/lib.rs)) that an admin controls, because real oracles can't be manipulated on demand |
| Lending demo | Computes a borrow limit and emits an event. **Moves no tokens** |
| Guard Oracle (SEP-40) | Real, tested, deployed to testnet. The Blend comparison runs in the test suite against Blend's own pool WASM; we did not deploy a Blend pool on testnet |
| RedStone / Chainlink adapters | Written against their published interfaces ([docs/ORACLES.md](docs/ORACLES.md)). If a deployed contract differs, that source reads as `Unavailable`, never as a price |
| Mainnet | Not deployed |

**Known limits**
- A median protects against a **minority** of bad sources. If most configured oracles collude or share a broken upstream, the guard follows them. Choose independent sources and set `min_sources` accordingly.
- `report()` and `get_price()` make one cross-contract call per source (max 8), so cost grows with the source count.
- Timestamps above 10¹¹ are treated as milliseconds. That is a heuristic, documented in `sources.rs`.

## Project layout

```text
contracts/
  price-guard/     the guard: src/lib.rs (algorithm), src/sources.rs (oracle adapters), src/test.rs
  mock-oracle/     admin-controlled SEP-40 oracle for the attack demo
  lending-demo/    borrow-limit consumer that only trusts the guard
  guard-oracle/    SEP-40 oracle over Price Guard (drop-in for Blend); tests/blend.rs
scripts/deploy-testnet.sh   deploy + scenarios + self-check
web/               Next.js site with the live oracle board
docs/              build plan, oracle sources
```

---

Built by **Plutoski** for **Stellar Hacks: Full Orbit** (December 2026). MIT licence.
