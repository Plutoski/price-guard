# Price Guard

**Stop a Blend pool that already exists from lending on a bad price. Anyone can press the button.**

In February 2026, one manipulated price [drained more than $10M](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain) from a Blend lending pool on Stellar. A live Blend pool can never change its oracle, so a better oracle cannot help it. But it can change its admin. Hand that role to **Pool Breaker**, and anyone can pause borrowing when the pool's price disagrees with independent oracles, then reopen it once prices agree again. Users can still repay and withdraw.

The second opinion comes from **Price Guard**: a Soroban contract that reads Reflector, RedStone and Chainlink, takes the median, and **refuses** to answer when prices are stale, missing or manipulated.

[![CI](https://github.com/Plutoski/price-guard/actions/workflows/ci.yml/badge.svg)](https://github.com/Plutoski/price-guard/actions/workflows/ci.yml)
![tests](https://img.shields.io/badge/contract%20tests-70%20passing-2b5cff)
![network](https://img.shields.io/badge/Stellar-testnet-0b1020)
![license](https://img.shields.io/badge/license-MIT-lightgrey)

- **Press the breaker yourself:** https://price-guard-theta.vercel.app lets you fake a pool's price, race the attacker and pause the pool. It is a simulation in your browser, and each step the replay recorded links to its testnet transaction
- **Run it:** `./demo.sh` replays that hack against three Blend pools on your own computer. It needs only Rust
- **Proof on testnet:** an account with no role in the pool [paused it](https://stellar.expert/explorer/testnet/tx/3178689a9bd4430272bf597c313ad0074b744d2819bf7fc8c1f4340597edb42a), and the pool then [refused the February loan](https://stellar.expert/explorer/testnet/tx/802b8f838220b8c16b5e4c9d69b332702af4a9986b8c2a54f0db32998bffa109). [More transactions](#testnet-proof)
- **Put it on your pool:** [step-by-step guide for Blend pool owners](docs/ADOPT.md)
- **Creating a new pool instead?** [Guard Oracle](#an-oracle-for-new-blend-pools) is a SEP-40 oracle that answers only when independent oracles agree, tested against the real Blend v2 pool contract
- **Built for:** [Stellar Hacks: Full Orbit](https://dorahacks.io/hackathon/stellar-hacks-full-orbit/detail)

> **Status:** testnet only. The live guard reads real oracle feeds; the attack scenarios use mock oracles, because we do not control the real ones. The lending demo computes limits and moves no tokens. Details in [What is real](#what-is-real-and-what-is-not).

---

## The problem

On 22 February 2026 an attacker manipulated the thin USTRY/USDC market on Stellar's DEX. Reflector reported the price it saw, and the YieldBlox DAO pool on Blend v2 lent [61.2M XLM and 1M USDC](https://blockaid.io/blog/73-quarantined-how-blockaid-and-stellar-validators-contained-a-10m-price-manipulation-attack) against the inflated collateral. Neither Blend's contracts nor Reflector's were broken. The pool trusted a single price source, and nothing compared it with a second one.

That comparison is what Price Guard does. With an independent second source, a price that far out is refused. Without one, the guard cannot be set up at all, because it requires at least two.

Doing this by hand is real work. Reflector, RedStone and Chainlink each have a different interface, decimal scale and timestamp unit. (Pyth is also on Stellar; Price Guard has no adapter for it yet.)

Stellar's own [DeFi security standards](https://stellar.org/blog/ecosystem/stellar-defi-security-standards-and-best-practices) recommend multi-source prices, deviation guards and circuit breakers that pause sensitive functions. This repository has all three:

| You are | Use | What it does |
|---|---|---|
| running a Blend pool that already exists | [Pool Breaker](#a-breaker-for-pools-that-already-exist) | anyone can pause borrowing when your pool's price goes wrong |
| about to create a Blend pool | [Guard Oracle](#an-oracle-for-new-blend-pools) | your pool only ever sees prices that independent oracles agree on |
| writing your own contract | [Price Guard](#use-it-from-your-contract) | one call returns an agreed price or a typed refusal |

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
- `freeze()`: makes the settings permanent. After that nobody, the admin included, can change which oracles are trusted.
- A source that can't be read (wrong interface, no data, overflow) is **never** turned into a price. It is marked `Unavailable`.

**Why Stellar's oracles are load-bearing here:** remove the oracle reads and the contract has nothing to guard. The adapters in [`contracts/price-guard/src/sources.rs`](contracts/price-guard/src/sources.rs) call:

| Oracle | Call | Arrives as |
|---|---|---|
| Reflector (and any SEP-40 oracle) | `lastprice(asset)`, `decimals()` | `i128`, seconds |
| RedStone single feed | `read_price_and_timestamp()`, `decimals()` | `U256`, milliseconds |
| Chainlink Data Feeds proxy | `latest_round(feed_id, 18)` | `I256`, 18 decimals |

Testnet addresses and where each interface comes from: [`docs/ORACLES.md`](docs/ORACLES.md).

### Settings that would defeat the guard are rejected

| Rule | The attack it stops |
|---|---|
| Each oracle contract may appear once | one bad oracle listed twice forms its own quorum |
| `min_sources` is at least 2 and a strict majority | a minority answers while the honest feeds are down |
| Every feed has its own `max_age` | a slow feed's long limit hides a fast feed that stopped |
| `freeze()`, and an event on every change | an admin key quietly swaps the oracles |

## A breaker for pools that already exist

A Blend pool can never change its oracle, but it can change its admin. [`contracts/pool-breaker`](contracts/pool-breaker/src/lib.rs) is a contract to hand that role to:

| Call | Who | What it does |
|---|---|---|
| `trip(asset)` | anyone | pauses borrowing if the price the pool is using is too far from a Price Guard's, or if the guard's own sources disagree |
| `reset()` | anyone | lifts the pause once every watched price agrees and a cooldown has passed; Blend's own backstop rules then decide the status |
| `release(new_admin)` | owner | hands the admin role back. This is the owner's only power |

While paused, users can still supply, repay and withdraw. The breaker uses Blend's *admin* on-ice status, because the ordinary one can be lifted by anyone through the pool's `update_status`.

Blend v2.1 pools run [the same pool code with a new backstop](https://github.com/blend-capital/blend-ui/pull/238), so the breaker fits both.

Tested against the real Blend v2 pool contract: with the breaker tripped, a pool stuck on the manipulated oracle still believes USTRY is worth $106.74 and refuses both February loans. On testnet, [a second account with no role in the pool tripped it](https://stellar.expert/explorer/testnet/tx/3178689a9bd4430272bf597c313ad0074b744d2819bf7fc8c1f4340597edb42a), both loans were refused, and once the price recovered [the same account reopened the pool](https://stellar.expert/explorer/testnet/tx/2c2b05a625a17e2026c406a68dc510026300a823e2882afbb0726135be5db44b).

**Its limits:**
- It is a race. A loan taken before someone calls `trip` goes through ([there is a test for this](contracts/guard-oracle/tests/blend.rs)). It needs somebody watching; Guard Oracle does not.
- Whoever can move the pool's price can also cause a pause. That stops new borrowing for a while, but takes no money.
- While the breaker is admin, the owner cannot add or change reserves without taking the role back first.

## An oracle for new Blend pools

A Blend pool takes **one oracle address** and calls SEP-40 `lastprice(Asset::Stellar(token))` and `decimals()`. [`contracts/guard-oracle`](contracts/guard-oracle/src/lib.rs) is that oracle: each asset is priced by its own Price Guard, and when a guard refuses, `lastprice` returns `None`, so the pool stops instead of lending on a bad price. Blend [fixes a pool's oracle when the pool is created](https://docs.blend.capital/pool-creators/selecting-an-oracle), so this is for **new pools**. Existing pools can use [Pool Breaker](#a-breaker-for-pools-that-already-exist). Blend's docs also recommend combining several price sources.

Because a pool cannot change its oracle, the oracle should not change underneath it either. Guard Oracle can be frozen too, and it refuses to freeze until every guard behind it is frozen.

[`tests/blend.rs`](contracts/guard-oracle/tests/blend.rs) runs the **unmodified Blend v2 pool WASM** (from `blend-contract-sdk` 2.25.0, MIT, [fixtures](contracts/guard-oracle/tests/fixtures/blend/README.md)) in two pools that differ only in their oracle.

**The February hack, replayed on Stellar testnet with its on-chain amounts and prices.** One oracle reports USTRY at $106.74 instead of $1.06. Every answer below links to its transaction, refusals included:

| Loan | Pool on one oracle [`CCIO7F…D34V`](https://stellar.expert/explorer/testnet/contract/CCIO7FEDUL43GEQKECDXPDCJUCTFNK3TUI2OMANU3UW7GT7JES4TD34V) | Pool on Guard Oracle [`CA6BRS…6IKD`](https://stellar.expert/explorer/testnet/contract/CA6BRSZU66CZ4W6DKMVLDA2T2W2QFJGN2KGWRDNBBKCCBTWZTISP6IKD) | Pool on one oracle, breaker tripped [`CDLQKE…EXB6`](https://stellar.expert/explorer/testnet/contract/CDLQKEF7LCQ27MNVTSE6CRTVAUGIYLM67XRXODOQKSAIT5YEFRAPEXB6) |
|---|---|---|---|
| Control at the honest price: 1,000,196 USDC against 13,003 USTRY | [refused](https://stellar.expert/explorer/testnet/tx/7bd6c112b2589a0cb16f5743b15da61917d81302671df1e5dbb3c31f54b206e9) | [refused](https://stellar.expert/explorer/testnet/tx/cd03dc86f48af6dfb96d2ab8c6731d2df0bf9d29f4d5768873f9acf461313717) | |
| Same loan once one oracle [reports $106.74](https://stellar.expert/explorer/testnet/tx/7075df8d80ed23b7d6ec073d8143e40fb22d3df183aef9d4aade2b177c7b5487) | **[lent](https://stellar.expert/explorer/testnet/tx/429cc43a9bac5f5abeb6f2fb4bcecfea1c6832afd8973b30520f8c2585a3085a)** | [refused](https://stellar.expert/explorer/testnet/tx/0108e23ea3e6a6e31c2b8daaaffbeab24a7c3fa49d6f2ea39bb9da2f6f5fcfab) | [refused](https://stellar.expert/explorer/testnet/tx/802b8f838220b8c16b5e4c9d69b332702af4a9986b8c2a54f0db32998bffa109) |
| 61,249,278 XLM after 140,000 more USTRY | **[lent](https://stellar.expert/explorer/testnet/tx/8245d9e2b80de2447dee4852ee653ee892559aa3ac6cbcc8ba8e222d77038e8a)** | [refused](https://stellar.expert/explorer/testnet/tx/d671777ae226aad859bb93aada6c379282d75188c236f97d8b263e9c076af3cd) | [refused](https://stellar.expert/explorer/testnet/tx/4038198f070226fef1d928f5354bacf54e3d0e63425b80369ab9b38602ee1d5e) |
| Honest loan: 100,000 USDC | | [lent](https://stellar.expert/explorer/testnet/tx/61006f23888247014a5fcbf7919b7767c968c12183fcaf2a814a5c495dbafc9c) | [lent](https://stellar.expert/explorer/testnet/tx/e2b763a60cb55db3c703a2ba08b432c6b012e541339871499f145ab42d24c62e) after reset |
| Lost by the pool | **$10.86M** in test tokens, against $162k of collateral | $0 | $0 |

**See it happen in one transaction:** open [the refused 61M XLM loan](https://stellar.expert/explorer/testnet/tx/d671777ae226aad859bb93aada6c379282d75188c236f97d8b263e9c076af3cd) and click the double arrow beside `borrow(…)`. The third oracle answers `1067372830` ($106.74), the USTRY guard answers `10574237` ($1.06) with `used: 2`, and Blend refuses with error 1205. The explorer's status says "Successful" because the attempt was recorded; the pool lent nothing.

The tokens are worthless test tokens and the oracles are mocks; the replay gives USTRY two honest ones beside the manipulated one. Sources, and which inputs are ours: [docs/YIELDBLOX.md](docs/YIELDBLOX.md).

**A general attack**, with 1,000,000 USDC of liquidity and an attacker holding 1 BTC worth $100,000:

| Attack | Pool on one oracle | Pool on Guard Oracle |
|---|---|---|
| One of three feeds pumped 10x | **lends 300,000 USDC** | refuses; the honest $50,000 loan still works |
| Every feed 2 hours old | **keeps lending** | stops lending |

Run it: `cargo test -p guard-oracle --test blend`. It runs in CI on every push.

## Testnet proof

Run by the **Deploy to testnet** workflow ([`.github/workflows/deploy-testnet.yml`](.github/workflows/deploy-testnet.yml) → [`scripts/deploy-testnet.sh`](scripts/deploy-testnet.sh)). The script fails if any scenario does not produce its expected outcome. Full output: [`deployments/testnet.json`](deployments/testnet.json).

| Contract / scenario | Expected | Result | Transaction |
|---|---|---|---|
| Live guard [`CBGEX2…5K3N`](https://stellar.expert/explorer/testnet/contract/CBGEX2HSJNSFEZSE2SZ5ULE72P5M7KFOE3VL5UA5PUWTWHHBZUGG5K3N) (Reflector + RedStone + Chainlink BTC/USD) | deployed | `report()`: 3 of 3 oracles used, guarded price $44,974.15, spread 0.16% | [`711a3026…`](https://stellar.expert/explorer/testnet/tx/711a302626eb3f28820521cbbdd7bd624ef57b7489b9f4d250ebb8c1212a0fcf) |
| Live guard, `freeze()` | settings permanent | `is_frozen()` = true | [`cc949354…`](https://stellar.expert/explorer/testnet/tx/cc949354c30d8d073736cd0bfb4fff9857a3ccac15f6e8bb4f9892be0fea66f3) |
| Live Guard Oracle [`CBQTOM…TYE7`](https://stellar.expert/explorer/testnet/contract/CBQTOMF52IRAQ5U7AHFXULZQKWOPNXVNZJPYKSOGRBLP46UBUSMLTYE7), `lastprice(BTC)` | guarded price | $44,974.15 at 7 decimals | [`01e01e1d…`](https://stellar.expert/explorer/testnet/tx/01e01e1ddac6c407ab9df9977f636f4065376a3baa57d306dfd5b74476340d3b) (set_feed) |
| Live Guard Oracle, `freeze()` | feed map permanent | `is_frozen()` = true | [`1556cd49…`](https://stellar.expert/explorer/testnet/tx/1556cd49e4ce3ed6ded261ccbe63a99bc0bfe84256848920571341feaeef872c) |
| Control: three healthy oracles agree | approve | approved: lend $50,000 (3 oracles used) | [`46ea644c…`](https://stellar.expert/explorer/testnet/tx/46ea644c01e6a93165ac098b6d25a003ecfd53d8deb30aa685b6babfd79c5edb) |
| One oracle pumped 10x | approve at honest price | approved: lend $50,005 (2 oracles used) | [`d57cdf73…`](https://stellar.expert/explorer/testnet/tx/d57cdf7383b8a5735a0b52735f1be9bb1504aa07a6c190e41bc44f579d7a7f54) |
| Two oracles 2h stale | refuse (code 2) | refused, code 2; Guard Oracle `lastprice` = none | [`10106d5a…`](https://stellar.expert/explorer/testnet/tx/10106d5a581938795f6805b86f94116de78e6f9f7c8e9ab4d3b692c4ffa67115) |
| One down, two 20% apart | refuse (code 3) | refused, code 3; Guard Oracle `lastprice` = none | [`0129e5dd…`](https://stellar.expert/explorer/testnet/tx/0129e5dd5a8f1c9649659cf61eb3b6a441194146b81ace490cad016a0d8d594b) |

Deployed 2026-12-21 23:16 UTC. Testnet BTC prices are test data, not market prices.

## Try it

**Website:** the live board reads `report()` from testnet in your browser (a read-only simulation, nothing is signed). The breaker panel and the [attack panel](https://price-guard-theta.vercel.app/#try) do not touch the chain: they apply the contracts' rules in TypeScript, and [tests](web/tests) check them against the results recorded on testnet. The breaker panel also shows the race you can lose: a loan taken before anyone presses the breaker is gone. The attack panel shows the attack that works: two of three oracles lying together.

**Command line** (needs the [Stellar CLI](https://developers.stellar.org/docs/tools/cli)):

```bash
# the live guard's verdict right now
stellar contract invoke --network testnet --source <any-funded-key> \
  --id CBGEX2HSJNSFEZSE2SZ5ULE72P5M7KFOE3VL5UA5PUWTWHHBZUGG5K3N -- report
```

## How to run

Requirements: Rust (stable) with the `wasm32v1-none` target, Node 22, and the Stellar CLI v23 or newer.

```bash
# the demo: the February hack against three Blend pools, printed step by step (Rust only)
./demo.sh

# contracts: 70 tests, including the Blend pool tests (CI also runs cargo fmt --check and clippy)
cargo test

# build the WASM
stellar contract build

# deploy everything to testnet and run the 4 scenarios (creates a throwaway funded key)
./scripts/deploy-testnet.sh          # writes deployments/testnet.json

# replay the YieldBlox hack on testnet against two real Blend pools
./scripts/replay-yieldblox.sh        # writes deployments/yieldblox-replay.json

# website (reads deployments/testnet.json if present)
cd web && npm ci && npm run dev      # http://localhost:3000
npm test                             # both website panels against the recorded testnet results
```

No environment variables or secrets are needed. The deploy script generates its own testnet key.

## Tests

`cargo test` runs 70 tests across the workspace. Highlights:

| Test | Shows |
|---|---|
| `a_manipulated_source_is_voted_out` | a +50% feed is marked `Outlier`; the price comes from the honest median |
| `a_pumped_oracle_cannot_inflate_the_loan` | a 10x pump on one of three feeds leaves the borrow limit at the honest price |
| `too_many_stale_sources_are_refused` | `NotEnoughFreshSources`, no price returned |
| `two_disagreeing_sources_are_refused` | `SourcesDisagree`, and `report().price == 0` |
| `reads_redstone_and_chainlink_formats` | U256 / milliseconds and I256 / 18 decimals normalise to the same price |
| `wrong_interface_is_unavailable_not_a_crash` | pointing a source at the wrong contract can't break the guard |
| `one_oracle_listed_twice_cannot_form_a_quorum` | the same contract is rejected even under another asset name or adapter |
| `a_minority_cannot_answer_while_the_others_are_down` | two pumped feeds of five cannot speak for three stale ones |
| `a_frozen_guard_can_never_be_changed` | after `freeze()` even the admin is refused |
| `freezing_needs_frozen_guards_and_is_permanent` | a frozen Guard Oracle has no admin left behind it |
| `extreme_values_neither_crash_nor_move_the_price` | largest and smallest prices, absurd decimals, far-future timestamps |
| `known_limit_a_colluding_majority_wins` | documents what a median **cannot** stop |
| `february_2026_hack_drains_the_single_oracle_pool` | real Blend v2 pool: the YieldBlox loans go through on one manipulated oracle |
| `february_2026_hack_fails_against_the_guarded_pool` | the same loans are refused; honest borrowing still works |
| `breaker_stops_the_february_hack_on_an_existing_pool` | with no signatures at all, a stranger pauses the pool and both hack loans fail |
| `breaker_cannot_be_used_to_harass_a_healthy_pool` | honest prices, small gaps and stale feeds cannot trip it |
| `breaker_can_trip_again_after_blend_froze_and_reopened_the_pool` | the breaker follows the pool's real status, not its own memory |
| `random_lies_never_move_the_price_out_of_the_band` | random lying minorities never push an answer outside the allowed band |
| `known_limit_a_loan_taken_before_the_trip_goes_through` | documents that the breaker is a race |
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
| Live guard reading Reflector, RedStone, Chainlink BTC/USD | Real testnet feeds. Testnet feeds update slowly (we saw 30 to 60 minute gaps), so the live guard accepts RedStone and Chainlink prices up to **2 hours** old and Reflector up to **15 minutes**; the attack-demo guard uses **10 minutes** for all. A source past its limit shows `Stale` on the board |
| Attack scenarios | **Mock oracles** ([`contracts/mock-oracle`](contracts/mock-oracle/src/lib.rs)) that an admin controls, because we do not control the real oracles |
| Lending demo | Computes a borrow limit and emits an event. **Moves no tokens** |
| Guard Oracle (SEP-40) | Real, tested, deployed to testnet. The Blend comparison runs in the test suite and on testnet, against pools made from Blend's own unmodified WASM. We deployed those pools ourselves, with mock oracles and test tokens; no third-party pool uses Guard Oracle yet |
| Pool Breaker | Real, tested, and run on testnet as admin of a pool we deployed ourselves. In that run it was tripped before the attacker borrowed. No third-party pool uses it |
| RedStone / Chainlink adapters | Written against their published interfaces ([docs/ORACLES.md](docs/ORACLES.md)). If a deployed contract differs, that source reads as `Unavailable`, never as a price |
| Website attack panel | A simulation in your browser. Its results are tested against the four recorded testnet runs |
| Mainnet | Not deployed |

**Known limits**
- A median protects against a **minority** of bad sources. If most configured oracles collude or share a broken upstream, the guard follows them (there is a test for this). "Independent" is the operator's job: two feeds that read the same thin market are really one source.
- Until `freeze()` is called, the admin can replace every oracle. The live testnet guard is frozen at deploy.
- An asset with only one price source cannot be guarded.
- **Not audited.** Our own [security self-review](docs/SECURITY.md) found and fixed three bugs, and lists the risks that remain.
- While a guard refuses, a Blend pool on Guard Oracle cannot do anything that needs that price, which from reading the code includes liquidations.
- `report()` and `get_price()` make one cross-contract call per source (max 8), so cost grows with the source count.
- Timestamps above 10¹¹ are treated as milliseconds. That is a heuristic, documented in `sources.rs`.

## Project layout

```text
contracts/
  price-guard/     the guard: src/lib.rs (algorithm), src/sources.rs (oracle adapters), src/test.rs
  mock-oracle/     admin-controlled SEP-40 oracle for the attack demo
  lending-demo/    borrow-limit consumer that only trusts the guard
  pool-breaker/    circuit breaker for existing Blend pools: anyone can trip or reset it
  replay-attacker/ borrower for the testnet hack replay: records Lent or Refused on chain
  guard-oracle/    SEP-40 oracle over Price Guard (for new Blend pools); tests/blend.rs
demo.sh            the one-command demo
scripts/deploy-testnet.sh   deploy + freeze + scenarios + self-check
web/               Next.js site with the live oracle board
docs/              guide for pool owners, YieldBlox replay, oracle sources, security self-review
```

---

Built by **Plutoski** for **Stellar Hacks: Full Orbit** (December 2026). MIT licence.
