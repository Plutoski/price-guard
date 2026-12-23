# Put a guard on a Blend pool

For the person who holds the **admin key** of a Blend v2 pool, or is about to create one.

> **Testnet only for now.** Price Guard has [not been audited](SECURITY.md). Do not hand it a pool that holds real money.

| Your pool | Follow | What changes for users |
|---|---|---|
| already exists | [Pool Breaker](#a-pool-that-already-exists) | nothing, until someone trips it; then new borrowing pauses |
| is not created yet | [Guard Oracle](#a-new-pool) | the pool cannot act on a price that independent oracles do not agree on |

[`scripts/replay-yieldblox.sh`](../scripts/replay-yieldblox.sh) runs both paths on testnet, from deploying the guards to refusing the February loans. The commands below are the same calls with your own values.

You need the [Stellar CLI](https://developers.stellar.org/docs/tools/cli) (v23 or newer), Rust with the `wasm32v1-none` target, and a funded testnet key. Build once with `stellar contract build`.

```bash
export STELLAR_NETWORK=testnet
KEY=my-key                                  # the pool's admin key
ADMIN=$(stellar keys address $KEY)
WASM=target/wasm32v1-none/release
```

## 1. Deploy one Price Guard per asset

You need at least two **independent** price sources for each asset. Two feeds that read the same thin market count as one. An asset with a single source cannot be guarded.

This is the configuration of the live BTC/USD guard. Testnet addresses are in [ORACLES.md](ORACLES.md).

```bash
stellar contract deploy --wasm $WASM/price_guard.wasm --source $KEY -- --admin $ADMIN --config '{
  "sources": [
    { "source": { "Sep40": ["CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63", { "Other": "BTC" }] }, "max_age": 900 },
    { "source": { "RedStoneFeed": "CA4ANRUJLWRNEY6JT46LP2O7YM2R7HJWYWWIQUPW3WQEYXTV7GHIPC3L" }, "max_age": 7200 },
    { "source": { "Chainlink": ["CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4",
                                "01a0b4d920000332000000000000000000000000000000000000000000000000"] }, "max_age": 7200 }
  ],
  "max_future_drift": 120, "max_deviation_bps": 200, "min_sources": 2, "decimals": 14
}'
```

| Setting | Meaning | Choose |
|---|---|---|
| `max_age` | oldest price accepted from that source, in seconds | a little longer than the feed's normal update gap |
| `max_deviation_bps` | how far a source may sit from the median (200 = 2%) | wider for volatile assets; the maximum is 2000 |
| `min_sources` | how many must agree | at least 2, and always a strict majority |

Check it before you rely on it. Every source should say `Used` (status 0):

```bash
stellar contract invoke --id <GUARD> --source $KEY -- report
```

Then make the settings permanent, so that no key, yours included, can swap an oracle later:

```bash
stellar contract invoke --id <GUARD> --source $KEY -- freeze
```

## A pool that already exists

A Blend pool can never change its oracle, but it can change its admin.

**2. Deploy the breaker.** `guards` maps each reserve token to its Price Guard.

```bash
stellar contract deploy --wasm $WASM/pool_breaker.wasm --source $KEY -- --config '{
  "owner": "<ADMIN ADDRESS>",
  "pool": "<POOL>",
  "guards": { "<TOKEN>": "<GUARD>" },
  "max_deviation_bps": 500,
  "cooldown": 3600
}'
```

`max_deviation_bps` is the gap between the pool's price and the guarded one that allows a trip: 50 to 5000. `cooldown` is the shortest pause in seconds, up to 7 days. These settings are permanent; to change them, take the pool back and hand it to a new breaker.

**3. Check it agrees** with your pool's prices today. Expect `Agrees`:

```bash
stellar contract invoke --id <BREAKER> --source $KEY -- check --asset <TOKEN>
```

**4. Hand over the admin role.** Blend does this in two steps, so a typing mistake cannot lose the pool.

```bash
stellar contract invoke --id <POOL>    --source $KEY -- propose_admin --new_admin <BREAKER>
stellar contract invoke --id <BREAKER> --source $KEY -- accept_admin
```

**From then on:**

| Call | Who | When |
|---|---|---|
| `check --asset <TOKEN>` | anyone, free | to watch the pool; run it on a schedule |
| `trip --asset <TOKEN>` | anyone | when `check` says `Deviates` or `SourcesDisagree` |
| `reset` | anyone | when every watched asset agrees again and the cooldown has passed |

**To take the pool back**, the owner offers the role and the new admin accepts it on the pool:

```bash
stellar contract invoke --id <BREAKER> --source $KEY -- release --new_admin $ADMIN
stellar contract invoke --id <POOL>    --source $KEY -- accept_admin
```

**Know the limits.** It is a race: a loan taken before somebody calls `trip` goes through, so somebody has to be watching. While the breaker is admin, you cannot add or change reserves without taking the role back first.

## A new pool

**2. Deploy Guard Oracle and give it a guard per asset.**

```bash
stellar contract deploy --wasm $WASM/guard_oracle.wasm --source $KEY -- \
  --admin $ADMIN --decimals 7 --base '{"Other":"USD"}'

stellar contract invoke --id <GUARD_ORACLE> --source $KEY -- \
  set_feed --asset '{"Stellar":"<TOKEN>"}' --guard <GUARD>
```

**3. Check, then freeze.** Freezing is refused until every guard behind it is frozen.

```bash
stellar contract invoke --id <GUARD_ORACLE> --source $KEY -- lastprice --asset '{"Stellar":"<TOKEN>"}'
stellar contract invoke --id <GUARD_ORACLE> --source $KEY -- freeze
```

**4. Create the pool** with `<GUARD_ORACLE>` as its oracle. Blend fixes that choice for good.

**Know the limits.** When a guard refuses, the pool can do nothing that needs that price, which from reading Blend's code includes liquidations.

## What has been run, and what has not

| Step | Evidence |
|---|---|
| Deploy guards, breaker and Guard Oracle; `propose_admin`, `accept_admin`, `trip`, `reset` | run on testnet by the scripts, on pools we deployed: [`deployments/`](../deployments) |
| `check`, `release`, taking the pool back | [tests](../contracts/guard-oracle/tests/blend.rs) against Blend's own pool contract, not on testnet |
| A pool run by somebody else | not yet |
