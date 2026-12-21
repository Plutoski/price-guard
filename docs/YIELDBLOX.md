# Replaying the YieldBlox hack

On 22 February 2026 an attacker borrowed about $10.86M from the YieldBlox DAO pool on Blend v2, valued at the pool's own oracle prices. (Published loss estimates range from about $10.2M upwards.) [`contracts/guard-oracle/tests/blend.rs`](../contracts/guard-oracle/tests/blend.rs) replays its two loans against two pools that run the unmodified Blend v2 pool contract. The pools are identical except for their oracle.

```bash
cargo test -p guard-oracle --test blend february_2026
```

| Step | Amount | Pool on one oracle | Pool on Guard Oracle |
|---|---|---|---|
| Oracle reports USTRY at $106.7372830 instead of $1.0574237 | | believes it | votes it out |
| [Supply 1](https://stellar.expert/explorer/public/tx/b810ba4a8d7547bb024f17b58c32cc644533176206d0f8178d4ba0a545cb7597) | 13,003.2374199 USTRY | accepted | accepted |
| [Borrow 1](https://stellar.expert/explorer/public/tx/ae721cacee382bdecac8d2c47286ecd42cb4711f658bb2aec7cba60dc64a31ff) | 1,000,196.7040837 USDC | **lent** | refused |
| [Supply 2](https://stellar.expert/explorer/public/tx/81f304ae627ba294df0f9c0708a58a2fe770b39d65f8cd0efe1d7d6d6cc885a6) | 140,000 USTRY | accepted | accepted |
| [Borrow 2](https://stellar.expert/explorer/public/tx/3e81a3f7b6e17cc22d0a1f33e9dcf90e5664b125b9e61f108b8d2f082f2d4657) | 61,249,278.3064502 XLM | **lent** | refused |
| Result | | $10,857,337 gone against $161,789 of real collateral | nothing lost; a $100,000 loan the collateral supports still works |

Before the price is manipulated, the single-oracle pool refuses the first loan too. The price is the only thing that changes.

## On testnet

[`scripts/replay-yieldblox.sh`](../scripts/replay-yieldblox.sh) sends the same steps to Stellar testnet:

- It deploys Blend v2 from the same unmodified files. The pool, factory, backstop and emitter files have the hashes Blend lists for its [own testnet deployment](https://github.com/blend-capital/blend-utils/blob/main/testnet.contracts.json).
- A refused call normally never becomes a transaction. The borrower is therefore a small contract, [`replay-attacker`](../contracts/replay-attacker/src/lib.rs), that publishes each answer as an event: `Lent`, or `Refused` with Blend's error code. Code 1205 means the collateral does not support the loan.
- The tokens are worthless test tokens (`TUSDC`, `TXLM`, `TUSTRY`, `TBLND`) and the three oracles are mocks.
- The script fails unless every step has the outcome in the table above.

## Where the numbers come from

- **Supplies:** read from the two mainnet transactions above.
- **Borrows and oracle values:** the raw figures published in two independent analyses, [YieldBlox-10M-PoC](https://github.com/DK27ss/YieldBlox-10M-PoC) and [blnd-huntr](https://github.com/saariuslystoned/blnd-huntr). [Blockaid](https://blockaid.io/blog/73-quarantined-how-blockaid-and-stellar-validators-contained-a-10m-price-manipulation-attack) reports the same borrow totals.
- **Cause and transaction list:** [BlockSec](https://blocksec.com/blog/yieldblox-dao-incident-on-stellar-oracle-misconfiguration-enabled-a-10m-drain).

## What is ours

- **Risk factors.** We found no published record of the pool's factors on that day, so the replay uses 0.90 for every asset. A third test shows the guarded pool refuses both loans at 0.75, 0.95 and 0.99 as well.
- **Pool liquidity.** 1.5M USDC and 110M XLM, enough to cover both loans.
- **Two honest oracles.** The replay gives USTRY three price sources and manipulates one. We have not established that USTRY had three independent feeds on Stellar that day. If it did not, Price Guard could not have been set up for it: a guard needs at least two sources, and with exactly two, a disagreement means no price and no loan.
- **Simplified:** the attacker's earlier debt of about 14,000 USDC and the later liquidations are left out.

So the replay does not show that the hack would have been impossible. It shows that a Blend pool whose oracle needs independent sources to agree refuses these exact loans.
