# Price Guard

**In February 2026, one manipulated price [drained more than $10M](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain) from a lending pool on Stellar.** Price Guard makes independent oracles agree before a contract can use a price.

It is a Soroban contract that reads Reflector, RedStone and Chainlink on Stellar, takes the median, and **refuses** to answer when prices are stale, missing or manipulated.

[![CI](https://github.com/Plutoski/price-guard/actions/workflows/ci.yml/badge.svg)](https://github.com/Plutoski/price-guard/actions/workflows/ci.yml)
![tests](https://img.shields.io/badge/contract%20tests-70%20passing-2b5cff)
![network](https://img.shields.io/badge/Stellar-testnet-0b1020)
![license](https://img.shields.io/badge/license-MIT-lightgrey)

- **Run it:** `./demo.sh` replays that hack against three Blend pools on your own computer. It needs only Rust
- **Live site:** https://price-guard-theta.vercel.app (the board reads the live guard from testnet in your browser)
- **Proof on testnet:** see [Testnet proof](#testnet-proof): every scenario links to its transaction
- **For Blend pools that already exist:** [Pool Breaker](#a-breaker-for-pools-that-already-exist) lets anyone pause borrowing when the pool's price disagrees with a Price Guard
- **For whoever creates the next Blend pool:** [Guard Oracle](#an-oracle-for-new-blend-pools) is a SEP-40 oracle, tested against the real Blend v2 pool contract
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

Tested against the real Blend v2 pool contract: with the breaker tripped, a pool stuck on the manipulated oracle still believes USTRY is worth $106.74 and refuses both February loans. On testnet, [a second account with no role in the pool tripped it](https://stellar.expert/explorer/testnet/tx/465822e32be6982c238a150278764250bda77030b1114c197061387798b7a725), both loans were refused, and once the price recovered [the same account reopened the pool](https://stellar.expert/explorer/testnet/tx/fb0c41fe83aae3eae8735efafd4c2a900c8634c81cd3d8c9067b83bc68a5e1ac).

**Its limits:**
- It is a race. A loan taken before someone calls `trip` goes through ([there is a test for this](contracts/guard-oracle/tests/blend.rs)). It needs somebody watching; Guard Oracle does not.
- Whoever can move the pool's price can also cause a pause. That stops new borrowing for a while, but takes no money.
- While the breaker is admin, the owner cannot add or change reserves without taking the role back first.

## An oracle for new Blend pools

A Blend pool takes **one oracle address** and calls SEP-40 `lastprice(Asset::Stellar(token))` and `decimals()`. [`contracts/guard-oracle`](contracts/guard-oracle/src/lib.rs) is that oracle: each asset is priced by its own Price Guard, and when a guard refuses, `lastprice` returns `None`, so the pool stops instead of lending on a bad price. Blend [fixes a pool's oracle when the pool is created](https://docs.blend.capital/pool-creators/selecting-an-oracle), so this is for **new pools**. Existing pools can use [Pool Breaker](#a-breaker-for-pools-that-already-exist). Blend's docs also recommend combining several price sources.

Because a pool cannot change its oracle, the oracle should not change underneath it either. Guard Oracle can be frozen too, and it refuses to freeze until every guard behind it is frozen.

[`tests/blend.rs`](contracts/guard-oracle/tests/blend.rs) runs the **unmodified Blend v2 pool WASM** (from `blend-contract-sdk` 2.25.0, MIT, [fixtures](contracts/guard-oracle/tests/fixtures/blend/README.md)) in two pools that differ only in their oracle.

**The February hack, replayed on Stellar testnet with its on-chain amounts and prices.** One oracle reports USTRY at $106.74 instead of $1.06. Every answer below links to its transaction, refusals included:

| Loan | Pool on one oracle [`CATM5L…ITLB`](https://stellar.expert/explorer/testnet/contract/CATM5LL6TTAEX547HGMG4THMVVS5SJJKOK2ZR53CPKXVS2I6Z2PXITLB) | Pool on Guard Oracle [`CBJDY3…AM5X`](https://stellar.expert/explorer/testnet/contract/CBJDY3TEGRA4AASAJGBPGOLWTDR4UAJRCKKLFZMCIWXYHN3L6LC5AM5X) | Pool on one oracle, breaker tripped [`CASOXY…GNAE`](https://stellar.expert/explorer/testnet/contract/CASOXYDPRJGMJTHLIOV2X2A3CRYGHHTFXJ24GYXF4HP725A6OF4SGNAE) |
|---|---|---|---|
| Control at the honest price: 1,000,196 USDC against 13,003 USTRY | [refused](https://stellar.expert/explorer/testnet/tx/ab1ca7f62260a7695211e4caf32e4fa2928e0c313ef6399327980a3b24fb6356) | [refused](https://stellar.expert/explorer/testnet/tx/786b677311d40b3f69821706613f5049657a933f2bf3f50f3b62abacf638fad3) | |
| Same loan once one oracle [reports $106.74](https://stellar.expert/explorer/testnet/tx/dc157cc102fe0365daf9fcaf54995fa56f49f7322de90cf1a393c15a88cfe5f6) | **[lent](https://stellar.expert/explorer/testnet/tx/9c753818d9686f024a4635e644ed4c0bdd50a32617d277606fda55c23baa5f49)** | [refused](https://stellar.expert/explorer/testnet/tx/05c4dc3856f9ccba5885015d7fc4302ee6ae6614b15d5ce687bec82b693c542d) | [refused](https://stellar.expert/explorer/testnet/tx/5f70ebe7b1c1610f96cfc0cd33fce0a3acba2b4906e77bc6c1c15908ce80fa74) |
| 61,249,278 XLM after 140,000 more USTRY | **[lent](https://stellar.expert/explorer/testnet/tx/ec60c47dddddaf7b9f20c6b676917beb5bb05f9fdc14c2b024dc2674c8cd62f4)** | [refused](https://stellar.expert/explorer/testnet/tx/68ac75ad6334293545da0ccef45b1d51ec653399cc35b937cc2bb06ac81faa99) | [refused](https://stellar.expert/explorer/testnet/tx/94402756137aa9f473df7722326130ebad3fdb83b6ecd5ac37a3ab028f5505a8) |
| Honest loan: 100,000 USDC | | [lent](https://stellar.expert/explorer/testnet/tx/799f9c61f01de4be8f39af9be906184d679fa5fdd459e2d4fff81c5fc8dcf39e) | [lent](https://stellar.expert/explorer/testnet/tx/1223e0bb6dc9fe78e88172eb184e164fbcaa193afc2464cdd793d505f58221b1) after reset |
| Lost by the pool | **$10.86M** in test tokens, against $162k of collateral | $0 | $0 |

**See it happen in one transaction:** open [the refused 61M XLM loan](https://stellar.expert/explorer/testnet/tx/68ac75ad6334293545da0ccef45b1d51ec653399cc35b937cc2bb06ac81faa99) and click the double arrow beside `borrow(…)`. The third oracle answers `1067372830` ($106.74), the USTRY guard answers `10574237` ($1.06) with `used: 2`, and Blend refuses with error 1205. The explorer's status says "Successful" because the attempt was recorded; the pool lent nothing.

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
| Live guard [`CAF4EE…Y2Y3`](https://stellar.expert/explorer/testnet/contract/CAF4EENEJSRJKEG2ZM6SKAFEPZV65MAOZC32XWT7EYI4LPMI7J3FY2Y3) (Reflector + RedStone + Chainlink BTC/USD) | deployed | `report()`: 3 of 3 oracles used, guarded price $44,750.26, spread 0.17% | [`e4c24f6d…`](https://stellar.expert/explorer/testnet/tx/e4c24f6df87550e3ce4cc9bd50c9ffdcad5d13fd62bccb2a79a69bb7385dbf9b) |
| Live guard, `freeze()` | settings permanent | `is_frozen()` = true | [`e63bd547…`](https://stellar.expert/explorer/testnet/tx/e63bd54713aee883bca98b4761eaeaaa4cc6e3487c646e7a82985392cf5e1c52) |
| Live Guard Oracle [`CB4Z32…S6CN`](https://stellar.expert/explorer/testnet/contract/CB4Z32WP4BNZIWOLHVZ4UGHYPG6XYQITXYWWMYFM4FEXKPISHXLTS6CN), `lastprice(BTC)` | guarded price | $44,750.26 at 7 decimals | [`ea0e7856…`](https://stellar.expert/explorer/testnet/tx/ea0e7856964f06636b87a744eb6b098d65a3b1e0140a7f2cb03c91a278ccc087) (set_feed) |
| Live Guard Oracle, `freeze()` | feed map permanent | `is_frozen()` = true | [`0e37b38a…`](https://stellar.expert/explorer/testnet/tx/0e37b38ae83706be5f0bf89d7413e323b6ef444f36c9fae05a34f4d38ac62858) |
| Control: three healthy oracles agree | approve | approved: lend $50,000 (3 oracles used) | [`0c9b0381…`](https://stellar.expert/explorer/testnet/tx/0c9b03812a6c15cf9a5ed6a486e4027840f0c603319b1b6ce00c5e51a9806432) |
| One oracle pumped 10x | approve at honest price | approved: lend $50,005 (2 oracles used) | [`651542d4…`](https://stellar.expert/explorer/testnet/tx/651542d4a96247ba6641e3f6e66144b2e2ba0f7e391777e2695692da015d9a1f) |
| Two oracles 2h stale | refuse (code 2) | refused, code 2; Guard Oracle `lastprice` = none | [`8b343838…`](https://stellar.expert/explorer/testnet/tx/8b343838ec37b2e2930a0d12b21a15159f3d759ef64a64bb7e4ccbc293b15c61) |
| One down, two 20% apart | refuse (code 3) | refused, code 3; Guard Oracle `lastprice` = none | [`f79e15d6…`](https://stellar.expert/explorer/testnet/tx/f79e15d6da8421965f5445cec621751506a429811bc69081607d2cd10c3d4b8a) |

Deployed 2026-12-21 20:17 UTC. Testnet BTC prices are test data, not market prices.

## Try it

**Website:** the live board reads `report()` from testnet in your browser (a read-only simulation, nothing is signed).

**Command line** (needs the [Stellar CLI](https://developers.stellar.org/docs/tools/cli)):

```bash
# the live guard's verdict right now
stellar contract invoke --network testnet --source <any-funded-key> \
  --id CAF4EENEJSRJKEG2ZM6SKAFEPZV65MAOZC32XWT7EYI4LPMI7J3FY2Y3 -- report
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
docs/              the YieldBlox replay, oracle sources
```

---

Built by **Plutoski** for **Stellar Hacks: Full Orbit** (December 2026). MIT licence.
