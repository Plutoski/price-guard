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

Run on 2026-12-21 20:45 UTC. Full output: [`deployments/yieldblox-replay.json`](../deployments/yieldblox-replay.json).

| Step | Pool on one oracle [`CD5AKR…OGUL`](https://stellar.expert/explorer/testnet/contract/CD5AKRR5JWW5T3EF7E5GINCT5LLEOTQBXEJXZUTB7RJHQBWZFEHDOGUL) | Pool on Guard Oracle [`CCO6FQ…3Y5D`](https://stellar.expert/explorer/testnet/contract/CCO6FQSJMVYWP5OLRFTAFHUK3LYOTQSCLWZYKZAR5CL6PQ7OYRR63Y5D) |
|---|---|---|
| Supply 1 | [Supplied](https://stellar.expert/explorer/testnet/tx/ef3580d59553f921525c8a1f95eeb3fecb9371f81b5b8be12dcc9f7932bf508b) | [Supplied](https://stellar.expert/explorer/testnet/tx/cbb7f97abdca0dbe74123de7f9a57fc32001a8d8f1423e63f646746cba49eb97) |
| Control: borrow 1 at the honest price | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/f0198085086abf054ce28fa34ba9c3338a051041ddc35438a58550b5ac245f06) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/57fd788f85150c717618da2ce0f1e48bfc53694b6746dd262449657801e63e52) |
| Borrow 1 | [Lent](https://stellar.expert/explorer/testnet/tx/3190a022c4278aab427afa60b7d11363fe8326a2dcc743ada6362d9fc6bf3727) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/d1a8ca6798dbe12a2c88add326d4db9aff5df46b024da4a13af0d1ac2bb2c867) |
| Supply 2 | [Supplied](https://stellar.expert/explorer/testnet/tx/556c5fb81d9252b7b1d54570ac6dc3fd28f80ec22c0664285f8fae1240bbc602) | [Supplied](https://stellar.expert/explorer/testnet/tx/2277f007c734220c207ecaf0cfd1a3fdf75a1920920f8f8c8b1b49f00853144b) |
| Borrow 2 | [Lent](https://stellar.expert/explorer/testnet/tx/29dd58586671c89de546d580fcb6849d32940c1d298d8e99858c97d2e47c1c5d) | [Refused, code 1205](https://stellar.expert/explorer/testnet/tx/bc502ecfb0335a8f61bc2ecd13e891bd303e80420a21b013e030f61b16753a1b) |
| Honest loan, 100,000 USDC | not run | [Lent](https://stellar.expert/explorer/testnet/tx/e35ad778feded22d492887ca3bec7332533c9affff05af334a0fc337705ad7e5) |
| USDC left of 1,500,000 | 499,803 | 1,400,000 |
| XLM left of 110,000,000 | 48,750,722 | 110,000,000 |

To read a refusal on stellar.expert, click the double arrow beside `borrow(…)`. The transaction status is "Successful" because the attempt was recorded; the pool's answer is in the `loan_attempt` event. In [the refused XLM loan](https://stellar.expert/explorer/testnet/tx/bc502ecfb0335a8f61bc2ecd13e891bd303e80420a21b013e030f61b16753a1b):

1. The third oracle's `lastprice` for USTRY returns `1067372830`, which is $106.7372830.
2. The USTRY guard's `get_price` returns `10574237` ($1.0574237) with `used: 2`: the third oracle was voted out.
3. The pool's `submit` fails with error 1205, and the event says `Refused, 1205`.

The guarded pool's missing 100,000 USDC is the honest loan. After the controls, [this transaction](https://stellar.expert/explorer/testnet/tx/019417920f196ca183993b4a6f9025255a3f7a67305b5ae4f93ba9aa35ff85e2) set the third oracle's USTRY price to $106.7372830.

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
