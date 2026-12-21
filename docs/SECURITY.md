# Security self-review

**This is not an audit.** The project reviewed its own code on 21 December 2026, with AI help. No independent security firm has looked at it. Do not use it with real money until one has.

Scope: `contracts/price-guard`, `contracts/pool-breaker` and `contracts/guard-oracle`. The lending demo, mock oracle and replay attacker are test tooling.

## Found and fixed

Each finding has a test that failed on the old code and passes on the new code.

### 1. Pool Breaker could refuse to trip a pool that was lending (high)

The breaker trusted its own record of the last trip instead of asking the pool. Two things can reopen a paused pool without the breaker knowing:

- the owner takes the admin role back, reopens the pool, then hands it to the breaker again;
- Blend moves the pool to frozen when 75% of its backstop is queued for withdrawal, then back to active when the queue empties.

The breaker then answered `AlreadyPaused` while borrowing was open, and `reset` refused to clear it because the price was still wrong. The pool had no working breaker until the price recovered.

**Fix:** `trip` now looks only at the pool's own status.
**Tests:** `breaker_can_trip_again_after_the_owner_took_the_pool_back_and_reopened_it`, `breaker_can_trip_again_after_blend_froze_and_reopened_the_pool`

### 2. `reset` could loosen an admin's freeze (medium)

If the owner froze the pool while holding the role and then gave it back, anyone could call `reset` and reopen it.

**Fix:** `reset` changes the pool only when it is still in the status the breaker set.
**Test:** `reset_never_loosens_an_admin_freeze`

### 3. Few output decimals could hide a disagreement (low)

Prices were rounded to the guard's output decimals before they were compared. At zero decimals, $1.06 and $1.94 both became 1 and "agreed". The guards in this repository use 7 decimals or more, but nothing stopped a careless setup, and very cheap tokens would suffer first.

**Fix:** prices are compared at 18 decimals and rounded only in the answer.
**Test:** `low_output_decimals_do_not_hide_a_disagreement`

## Accepted risks

Know these before using the contracts.

- **A refusing Guard Oracle stops more than loans.** In Blend, any action that needs a price fails while the guard refuses. From reading the code, that includes liquidations.
- **The breaker is a race.** A loan taken before `trip` goes through.
- **The breaker checks only the assets it was given.** It does not verify that every reserve in the pool has a guard.
- **The breaker trusts its guards.** Freeze every guard before use: an unfrozen guard's admin can change its oracles. Guard Oracle enforces this in `freeze`; the breaker does not.
- **No verdict is not a trip.** If too few of a guard's sources are fresh, the breaker cannot trip.
- **Handing a paused pool back.** If a trip was never reset and the owner returns the pool on admin on-ice, `reset` can still lift that status.
- **Independence cannot be checked on chain.** The guard rejects the same contract twice, but not two contracts that share an upstream.
- **With an even number of fresh sources, the band is measured from the average of the middle two.** With two sources, they may differ from each other by up to about twice `max_deviation_bps`.
- **A hostile source can use up the call's budget.** The call then fails, and no price is returned.

## How it was checked

| Check | Result |
|---|---|
| Manual reading of the three contracts against Blend v2's pool status rules | the findings above |
| Random attacks: 3 to 8 sources, with a minority lying about price and time | 1,500 cases on the old code and 300 on every test run: no answer left the honest price by more than the allowed band |
| Median against a sorted reference | 4,000 random sets, equal |
| `cargo mutants`: break the code in small ways and see whether a test notices | 259 small breaks that compile; the tests catch 251. By our reading the other 8 do not change behaviour (for example `>` and `>=` where both give the same answer) |
| `cargo audit` | two advisories, in `crypto-bigint` and `curve25519-dalek`, and two unmaintained crates. All four come from the Soroban test host. None is in the dependency tree of the three contracts' WASM |
| `cargo clippy -D warnings` | clean |

## Which code is on testnet

The testnet contracts linked in the README and in [YIELDBLOX.md](YIELDBLOX.md) were built from commit `3a3ce98`, which contains all three fixes: [deploy run](https://github.com/Plutoski/price-guard/actions/runs/50922494414), [replay run](https://github.com/Plutoski/price-guard/actions/runs/50922576592). The demo video shows an earlier run, made before the fixes; its records are in [`deployments/video`](../deployments/video).

## Reporting a problem

Open an issue on GitHub. Nothing here holds real funds.
